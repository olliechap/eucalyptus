//! PKG-03: the dedicated server's OCI image layout.

use euc_package::server_image::{
    build_closure, build_server_image, closure_from, elf_info, elf_linkage, prove_features,
    BaseImage, Linkage, LinkedCrate, ServerImageInput, ServerImageLayout, DESCRIPTOR_FILE,
    DYNAMIC_REFUSAL, SERVER_USER,
};
use euc_package::settings::{PackageSettings, SERVER_BASE_IMAGE_KEY};
use euc_package::{Arch, BuildId, PlatformTarget};
use euc_reflect::settings::{SettingValue, Values};

/// A little-endian ELF64 executable: a header, its program headers (type, offset, size) and,
/// with `needed`, a dynamic section with that many `DT_NEEDED` entries.
fn elf(interp: bool, needed: usize) -> Vec<u8> {
    elf_for(62, 2, interp, needed)
}

/// [`elf`] with its `e_machine` and `e_type`.
fn elf_for(machine: u16, kind: u16, interp: bool, needed: usize) -> Vec<u8> {
    let mut headers: Vec<(u32, u64, u64)> = vec![(1, 0, 0)];
    if interp {
        headers.push((3, 0, 0));
    }
    let dynamic_at = 64 + 56 * (headers.len() as u64 + 1);
    let dynamic_len = 16 * (needed as u64 + 1);
    headers.push((2, dynamic_at, dynamic_len));
    let mut out = vec![0u8; 64];
    out[..4].copy_from_slice(b"\x7fELF");
    out[4] = 2;
    out[5] = 1;
    out[6] = 1;
    out[16..18].copy_from_slice(&kind.to_le_bytes());
    out[18..20].copy_from_slice(&machine.to_le_bytes());
    out[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    out[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    out[0x38..0x3a].copy_from_slice(&(headers.len() as u16).to_le_bytes());
    for (kind, offset, size) in headers {
        let mut h = [0u8; 56];
        h[..4].copy_from_slice(&kind.to_le_bytes());
        h[8..16].copy_from_slice(&offset.to_le_bytes());
        h[32..40].copy_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&h);
    }
    out.resize(dynamic_at as usize, 0);
    for i in 0..needed {
        out.extend_from_slice(&1u64.to_le_bytes());
        out.extend_from_slice(&(i as u64 * 8).to_le_bytes());
    }
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(b"server code");
    out
}

fn shared() -> Vec<LinkedCrate> {
    ["euc_kernel", "euc_netcode", "euc_gameplay"]
        .iter()
        .map(|name| LinkedCrate {
            name: (*name).into(),
            side: "shared".into(),
        })
        .collect()
}

fn image(
    binary: &[u8],
    crates: &[LinkedCrate],
    features: &[String],
    base: Option<BaseImage>,
) -> Result<ServerImageLayout, euc_package::PackageError> {
    build_server_image(&ServerImageInput {
        binary_name: "arena_server",
        binary,
        notices: "NOTICES\n",
        build_id: BuildId(0x1234),
        arch: Arch::X86_64,
        health_port: 7777,
        crates,
        features,
        base,
        accepted: &[],
        accepted_unsigned: false,
        accepted_dev: false,
    })
}

fn static_image() -> ServerImageLayout {
    image(
        &elf(false, 0),
        &shared(),
        &["euc_kernel/default".into()],
        None,
    )
    .unwrap()
}

/// The tar layer's entries: (path, mode, uid, gid, mtime, size).
fn entries(tar: &[u8]) -> Vec<(String, u32, u64, u64, u64, usize)> {
    let octal = |field: &[u8]| {
        let text = std::str::from_utf8(field)
            .unwrap()
            .trim_matches(['\0', ' ']);
        u64::from_str_radix(text, 8).unwrap()
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at + 512 <= tar.len() && tar[at] != 0 {
        let h = &tar[at..at + 512];
        let name = std::str::from_utf8(&h[..100])
            .unwrap()
            .trim_end_matches('\0')
            .to_string();
        let size = octal(&h[124..136]) as usize;
        out.push((
            name,
            octal(&h[100..108]) as u32,
            octal(&h[108..116]),
            octal(&h[116..124]),
            octal(&h[136..148]),
            size,
        ));
        at += 512 + size.div_ceil(512) * 512;
    }
    out
}

#[test]
fn server_image_is_deterministic() {
    let (a, b) = (static_image(), static_image());
    assert_eq!(a.files, b.files);
    assert_eq!(a.image, b.image);
    // The OCI layout's files, each blob named by its sha256.
    let names: Vec<&str> = a.files.keys().map(String::as_str).collect();
    assert!(
        names.contains(&"oci-layout") && names.contains(&"index.json"),
        "{names:?}"
    );
    assert!(names.contains(&DESCRIPTOR_FILE));
    assert_eq!(
        names
            .iter()
            .filter(|n| n.starts_with("blobs/sha256/"))
            .count(),
        3
    );
    use sha2::{Digest as _, Sha256};
    for (name, bytes) in &a.files {
        if let Some(hex) = name.strip_prefix("blobs/sha256/") {
            let sum: String = Sha256::digest(bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(hex, sum);
        }
    }
    // Both digests name the manifest; another binary is another image.
    assert!(a.image.oci_digest.starts_with("sha256:"));
    let manifest = &a.files[&format!("blobs/sha256/{}", &a.image.oci_digest[7..])];
    assert_eq!(a.image.digest, euc_package::Digest::of(manifest));
    let mut other = elf(false, 0);
    other.push(1);
    let c = image(&other, &shared(), &[], None).unwrap();
    assert_ne!(c.image.oci_digest, a.image.oci_digest);
    // Canonical JSON: sorted keys, no spaces.
    let index = std::str::from_utf8(&a.files["index.json"]).unwrap();
    assert!(
        !index.contains(' ') && index.starts_with("{\"manifests\":"),
        "{index}"
    );
    // Every tar entry has mtime 0, uid and gid 0 and an explicit mode, in sorted order.
    let layer = entries(a.layer().unwrap());
    let paths: Vec<&str> = layer.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(
        paths,
        ["server/", "server/NOTICES.txt", "server/arena_server"]
    );
    for (path, mode, uid, gid, mtime, _) in &layer {
        assert_eq!((*uid, *gid, *mtime), (0, 0, 0), "{path}");
        assert!(*mode != 0, "{path}");
    }
    assert_eq!(layer[2].1, 0o555);
    assert_eq!(layer[2].5, elf(false, 0).len());
}

#[test]
fn server_image_has_no_client_crate() {
    let mut crates = shared();
    crates.push(LinkedCrate {
        name: "euc_render".into(),
        side: "client".into(),
    });
    let err = image(&elf(false, 0), &crates, &[], None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("euc_render (client)"), "{err}");
    let mut crates = shared();
    crates.push(LinkedCrate {
        name: "euc_verify_harness".into(),
        side: "tool".into(),
    });
    assert!(image(&elf(false, 0), &crates, &[], None).is_err());
    for feature in ["euc_diagnostics/tools", "euc_gameplay/editor"] {
        let err = image(&elf(false, 0), &shared(), &[feature.into()], None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(feature), "{err}");
    }
    // The proof is in the labels and the descriptor.
    let ok = static_image();
    let labels = &ok.config().unwrap()["config"]["Labels"];
    assert_eq!(labels["org.eucalyptus.editor"], "false");
    assert_eq!(labels["org.eucalyptus.tools"], "false");
    let descriptor: serde_json::Value = serde_json::from_slice(&ok.files[DESCRIPTOR_FILE]).unwrap();
    assert_eq!(
        descriptor["features_proof"],
        serde_json::json!({"editor": false, "tools": false, "test_only": false})
    );
    assert_eq!(labels["org.eucalyptus.test-only"], "false");
    assert!(prove_features(&shared(), &["euc_platform/window".into()]).is_ok());
}

#[test]
fn the_closure_comes_from_cargo_tree_and_metadata() {
    let metadata = serde_json::json!({"packages": [
        {"name": "arena", "metadata": {"euc": {"side": "server"}}},
        {"name": "euc_kernel", "metadata": {"euc": {"side": "shared"}}},
        {"name": "euc_render", "metadata": {"euc": {"side": "client"}}},
    ]})
    .to_string();
    let tree = "arena v0.1.0 (/w/arena)|default\n\
                euc_kernel v0.1.0 (/w/kernel)|default,jobs\n\
                serde v1.0.0|derive,std\n\
                euc_kernel v0.1.0 (/w/kernel)|default,jobs (*)\n";
    let (crates, features) = closure_from(tree, &metadata).unwrap();
    let names: Vec<&str> = crates.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["arena", "euc_kernel"]);
    assert_eq!(
        features,
        ["arena/default", "euc_kernel/default", "euc_kernel/jobs"]
    );
    let tree = format!("{tree}euc_render v0.1.0 (/w/render)|tools\n");
    let (crates, features) = closure_from(&tree, &metadata).unwrap();
    assert!(prove_features(&crates, &features).is_err());
}

/// TELE-26: the image's environment carries its release id under the name the server host
/// reads, so a shipped server's telemetry names its release and not `dev`.
#[test]
fn the_image_carries_its_release_id_for_the_server() {
    use euc_package::server_image::RELEASE_ENV;
    assert_eq!(RELEASE_ENV, euc_telemetry::RELEASE_ENV);
    let layout = static_image();
    let config = layout.config().unwrap();
    let want = format!("{RELEASE_ENV}={}", layout.image.build_id.to_hex());
    assert_eq!(config["config"]["Env"], serde_json::json!([want]));
    let value = want.split_once('=').unwrap().1;
    assert_eq!(
        euc_telemetry::BuildId::from_release_env(Some(value))
            .unwrap()
            .0,
        layout.image.build_id.0
    );
}

#[test]
fn runs_as_non_root() {
    let config = static_image().config().unwrap();
    let user = config["config"]["User"].as_str().unwrap();
    assert_eq!(user, SERVER_USER);
    let (uid, gid) = user.split_once(':').unwrap();
    assert!(uid.parse::<u32>().unwrap() != 0 && gid.parse::<u32>().unwrap() != 0);
    assert_eq!(static_image().image.user, SERVER_USER);
}

#[test]
fn the_entrypoint_names_the_packed_binary() {
    let layout = static_image();
    let config = layout.config().unwrap();
    assert_eq!(
        config["config"]["Entrypoint"],
        serde_json::json!(["/server/arena_server"])
    );
    assert_eq!(config["config"]["Cmd"], serde_json::json!([]));
    assert_eq!(
        config["config"]["ExposedPorts"],
        serde_json::json!({"7777/udp": {}})
    );
    assert_eq!(
        config["config"]["Labels"]["org.eucalyptus.health-port"],
        "7777"
    );
    assert_eq!(
        (config["os"].as_str(), config["architecture"].as_str()),
        (Some("linux"), Some("amd64"))
    );
    // The entrypoint is a file in the layer.
    let layer = entries(layout.layer().unwrap());
    assert!(layer
        .iter()
        .any(|e| format!("/{}", e.0) == "/server/arena_server"));
    assert_eq!(layout.image.entrypoint, ["/server/arena_server"]);
    // A path for a name, and port 0, are refused.
    let bad = build_server_image(&ServerImageInput {
        binary_name: "../sh",
        binary: &elf(false, 0),
        notices: "",
        build_id: BuildId(1),
        arch: Arch::X86_64,
        health_port: 7777,
        crates: &shared(),
        features: &[],
        base: None,
        accepted: &[],
        accepted_unsigned: false,
        accepted_dev: false,
    });
    assert!(bad.is_err());
}

#[test]
fn a_static_binary_packs_and_a_dynamic_one_is_refused() {
    assert_eq!(elf_linkage(&elf(false, 0)).unwrap(), Linkage::Static);
    assert_eq!(
        elf_linkage(&elf(true, 2)).unwrap(),
        Linkage::Dynamic {
            interpreter: true,
            needed: 2
        }
    );
    assert_eq!(
        elf_linkage(&elf(false, 1)).unwrap(),
        Linkage::Dynamic {
            interpreter: false,
            needed: 1
        }
    );
    assert!(elf_linkage(b"#!/bin/sh\necho no\n").is_err());
    for dynamic in [elf(true, 0), elf(false, 1)] {
        let err = image(&dynamic, &shared(), &[], None)
            .unwrap_err()
            .to_string();
        assert_eq!(err, DYNAMIC_REFUSAL);
    }
    // A real dynamically linked program, where the host has one.
    if let Ok(sh) = std::fs::read("/bin/sh")
        && sh.starts_with(b"\x7fELF")
        && sh[4] == 2
        && sh[5] == 1
    {
        assert!(matches!(elf_linkage(&sh).unwrap(), Linkage::Dynamic { .. }));
    }
    let scratch = static_image();
    assert!(!scratch.image.needs_base && scratch.image.base.is_none());
    // With a base, a dynamic binary packs and the layout says it needs assembling.
    let digest = format!("sha256:{}", "ab".repeat(32));
    let base = BaseImage::parse(&format!("gcr.io/distroless/cc-debian12@{digest}"))
        .unwrap()
        .unwrap();
    let layout = image(&elf(true, 3), &shared(), &[], Some(base.clone())).unwrap();
    assert!(layout.image.needs_base);
    assert_eq!(layout.image.base, Some(base));
    let manifest: serde_json::Value = serde_json::from_slice(
        &layout.files[&format!("blobs/sha256/{}", &layout.image.oci_digest[7..])],
    )
    .unwrap();
    let notes = &manifest["annotations"];
    assert_eq!(
        notes["org.opencontainers.image.base.name"],
        "gcr.io/distroless/cc-debian12"
    );
    assert_eq!(
        notes["org.opencontainers.image.base.digest"],
        digest.as_str()
    );
}

#[test]
fn the_base_image_setting_is_declared_and_read() {
    assert_eq!(BaseImage::parse("").unwrap(), None);
    assert_eq!(BaseImage::parse("debian:12").unwrap().unwrap().digest, None);
    assert!(BaseImage::parse("debian@sha256:short").is_err());
    let mut values = Values::new();
    values.set(
        SERVER_BASE_IMAGE_KEY,
        SettingValue::Text("debian:12".into()),
    );
    let settings = PackageSettings::from_values(&values).unwrap();
    assert_eq!(settings.server_base_image, "debian:12");
    assert_eq!(PackageSettings::default().server_base_image, "");
    let declared = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/build-ops/packaging-deployment.settings.ron"
    ))
    .unwrap();
    assert!(declared.contains("key: \"package.server_base_image\""));
}

#[test]
fn linux_server_names_the_dedicated_server_target() {
    let host = PlatformTarget::parse_server("linux-server").unwrap();
    assert_eq!(host.arch(), Arch::host().unwrap_or(Arch::X86_64));
    assert_eq!(
        PlatformTarget::parse_server("linux-server-arm64"),
        Some(PlatformTarget::DedicatedServer {
            arch: Arch::Aarch64
        })
    );
    assert_eq!(
        PlatformTarget::parse_server("linux-server-x86_64")
            .unwrap()
            .tag(),
        "server-linux-x86_64"
    );
    assert_eq!(PlatformTarget::parse_server("linux"), None);
    assert_eq!(PlatformTarget::parse_server("linux-server-mips"), None);
}

#[test]
fn a_binary_for_the_wrong_arch_is_refused() {
    // An x86_64 binary for an arm64 image, with and without a base.
    let base = BaseImage::parse("debian:12").unwrap();
    for base in [None, base] {
        let err = build_server_image(&ServerImageInput {
            binary_name: "arena_server",
            binary: &elf(false, 0),
            notices: "",
            build_id: BuildId(1),
            arch: Arch::Aarch64,
            health_port: 7777,
            crates: &shared(),
            features: &[],
            base,
            accepted: &[],
            accepted_unsigned: false,
            accepted_dev: false,
        })
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("machine 62") && err.contains("needs machine 183"),
            "{err}"
        );
    }
    // An aarch64 PIE packs for arm64.
    let arm = elf_for(183, 3, false, 0);
    assert_eq!(elf_info(&arm).unwrap().machine, 183);
    let ok = build_server_image(&ServerImageInput {
        binary_name: "arena_server",
        binary: &arm,
        notices: "",
        build_id: BuildId(1),
        arch: Arch::Aarch64,
        health_port: 7777,
        crates: &shared(),
        features: &[],
        base: None,
        accepted: &[],
        accepted_unsigned: false,
        accepted_dev: false,
    })
    .unwrap();
    assert_eq!(ok.config().unwrap()["architecture"], "arm64");
    // A relocatable object (type 1) is not an executable, with a base too.
    let err = image(
        &elf_for(62, 1, false, 0),
        &shared(),
        &[],
        BaseImage::parse("debian:12").unwrap(),
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("ELF type 1") && err.contains("(2)") && err.contains("(3)"),
        "{err}"
    );
    // A crafted header with offsets past the end is truncated, not a panic.
    let mut crafted = elf(false, 0);
    crafted[0x20..0x28].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(elf_info(&crafted)
        .unwrap_err()
        .to_string()
        .contains("truncated ELF file"));
    let mut crafted = elf(false, 0);
    crafted[0x38..0x3a].copy_from_slice(&u16::MAX.to_le_bytes());
    crafted[0x20..0x28].copy_from_slice(&(u64::MAX - 100).to_le_bytes());
    assert!(elf_info(&crafted).is_err());
}

/// The engine workspace this crate is in.
fn engine_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The dedicated server's target: `cargo tree` resolves for it without building anything.
const SERVER_TRIPLE: &str = "x86_64-unknown-linux-gnu";

#[test]
fn a_test_only_feature_on_any_crate_is_refused_and_named() {
    // PKG-18: `cargo build --all-targets` unifies dev-dependency features into the binary.
    for feature in [
        "test-faults",
        "test-net",
        "test-hooks",
        "test-crash-gate",
        "test-scene",
        "test-anything-new",
        "determinism-fixture",
        "cross-build-fixture",
    ] {
        let on = format!("euc_kernel/{feature}");
        let err = image(&elf(false, 0), &shared(), std::slice::from_ref(&on), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(&on), "{err}");
        assert!(err.contains("test-only"), "{err}");
    }
    // A feature that only contains the word is not refused.
    assert!(prove_features(&shared(), &["euc_kernel/fastest-path".into()]).is_ok());
    assert!(prove_features(&shared(), &["euc_kernel/tests".into()]).is_ok());
}

#[test]
fn a_closure_with_physics_test_faults_is_refused() {
    let (crates, features) = build_closure(
        &engine_root(),
        "euc_physics",
        SERVER_TRIPLE,
        &["test-faults".into()],
    )
    .unwrap();
    let err = prove_features(&crates, &features).unwrap_err().to_string();
    assert!(err.contains("euc_physics/test-faults"), "{err}");
}

#[test]
fn a_closure_with_platform_test_crash_gate_is_refused() {
    let (crates, features) = build_closure(
        &engine_root(),
        "euc_platform",
        SERVER_TRIPLE,
        &["test-crash-gate".into()],
    )
    .unwrap();
    let err = prove_features(&crates, &features).unwrap_err().to_string();
    assert!(err.contains("euc_platform/test-crash-gate"), "{err}");
}

#[test]
fn a_closure_with_platform_test_net_is_refused() {
    // Through transport, whose own `test-net` turns the platform's on.
    let (crates, features) = build_closure(
        &engine_root(),
        "euc_platform",
        SERVER_TRIPLE,
        &["test-net".into()],
    )
    .unwrap();
    let err = prove_features(&crates, &features).unwrap_err().to_string();
    assert!(err.contains("euc_platform/test-net"), "{err}");
}

#[test]
fn the_shipping_closure_packs() {
    // The networked gameplay a dedicated server links, over normal edges only: its
    // dev-dependencies' test features stay out.
    let (crates, features) =
        build_closure(&engine_root(), "euc_gameplay_net", SERVER_TRIPLE, &[]).unwrap();
    assert!(crates.iter().any(|c| c.name == "euc_physics"), "{crates:?}");
    let proof = prove_features(&crates, &features).unwrap();
    assert!(!proof.test_only && !proof.tools && !proof.editor);
}

#[test]
fn the_key_copier_s_closure_packs() {
    // PKG-16: the copier a server pod's init step runs is packed FROM scratch like the server,
    // so its build passes the same proof: no client or tool crate, no tools, editor or
    // test-only feature.
    let (crates, features) =
        build_closure(&engine_root(), "euc_keycopy", SERVER_TRIPLE, &[]).unwrap();
    assert_eq!(
        crates,
        [LinkedCrate {
            name: "euc_keycopy".into(),
            side: "server".into()
        }]
    );
    let proof = prove_features(&crates, &features).unwrap();
    assert!(!proof.test_only && !proof.tools && !proof.editor);
}
