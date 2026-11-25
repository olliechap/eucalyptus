//! Build integrity, the shared side (ACHT-06): manifests, the attestation and heartbeat bytes,
//! and the server's `IntegrityMonitor`.

use euc_anticheat::integrity::{
    module_set_digest, AcceptedManifests, Attestation, BuildDigest, BuildManifest, Heartbeat,
    IntegrityMonitor, IntegrityOutcome, IntegrityPolicy, IntegrityStamp, IntegrityVerdict,
    ManifestError, WireError, ATTESTATION_LEN, BUILD_MANIFEST_VERSION, DEV_REFUSED, EXECUTABLE,
    HEARTBEAT_LEN, HEARTBEAT_STOPPED, MODULES, NOT_ATTESTED, UNKNOWN_MANIFEST,
};
use euc_anticheat::{
    AntiCheatSettings, CaseBook, CasePolicy, MatchId, Severity, SubjectId, ViolationKind,
};

const MATCH: MatchId = MatchId(0x0123_4567_89ab_cdef_0011_2233_4455_6677);
const A: SubjectId = SubjectId::Connection(1);
const B: SubjectId = SubjectId::Connection(2);
/// 30 s heartbeats: a 60 s window.
const WINDOW: u64 = 60_000;

fn d(byte: u8) -> BuildDigest {
    BuildDigest([byte; 32])
}

fn name(s: &str) -> String {
    s.to_owned()
}

fn windows_manifest() -> BuildManifest {
    BuildManifest::new(
        "build-1",
        (name("game.exe"), d(1)),
        vec![
            (name("bin/audio.dll"), d(2)),
            (name("bin/render.dll"), d(3)),
        ],
    )
    .unwrap()
}

fn linux_manifest() -> BuildManifest {
    BuildManifest::new(
        "build-1",
        (name("game"), d(4)),
        vec![(name("lib/libaudio.so"), d(5))],
    )
    .unwrap()
}

/// What an honest client of this manifest attests.
fn honest(manifest: &BuildManifest) -> Attestation {
    Attestation {
        stamp: IntegrityStamp::Signed,
        manifest: manifest.manifest_digest(),
        executable: manifest.executable.1,
        modules: module_set_digest(&manifest.modules),
    }
}

fn dev() -> Attestation {
    Attestation {
        stamp: IntegrityStamp::Dev,
        manifest: BuildDigest::MISSING,
        executable: BuildDigest::MISSING,
        modules: BuildDigest::MISSING,
    }
}

fn policy(required: bool) -> IntegrityPolicy {
    let mut p = IntegrityPolicy::default();
    p.required = required;
    p.heartbeat_s = 30;
    p
}

fn monitor(required: bool) -> IntegrityMonitor {
    let accepted =
        AcceptedManifests::from_manifests(&[windows_manifest(), linux_manifest()]).unwrap();
    IntegrityMonitor::new(policy(required), accepted)
}

fn attest_at(m: &mut IntegrityMonitor, subject: SubjectId, a: &Attestation) -> IntegrityVerdict {
    m.connect(subject, 0);
    m.attest(subject, a, 5, 1_000).expect("connected")
}

// ---- digests and manifests ----

#[test]
fn a_file_digest_is_plain_blake3() {
    // blake3("abc"), the published test vector: the same bytes as ContentHash::of and
    // euc_package::Digest::of.
    assert_eq!(
        BuildDigest::of(b"abc").to_hex(),
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
    );
}

#[test]
fn digest_hex_round_trips_and_refuses_other_text() {
    let x = BuildDigest::of(b"x");
    assert_eq!(BuildDigest::from_hex(&x.to_hex()), Some(x));
    assert_eq!(BuildDigest::from_hex(&x.to_hex().to_uppercase()), None);
    assert_eq!(BuildDigest::from_hex(&x.to_hex()[..62]), None);
    assert_eq!(BuildDigest::from_hex(&"g".repeat(64)), None);
}

#[test]
fn composite_digests_are_pinned() {
    let m = windows_manifest();
    assert_eq!(m.manifest_digest().to_hex(), GOLDEN_MANIFEST);
    assert_eq!(m.module_digest().to_hex(), GOLDEN_MODULE_SET);
    assert_eq!(module_set_digest(&m.modules), m.module_digest());
}

/// Pinned: a change to either encoding or context string changes every published manifest id.
const GOLDEN_MANIFEST: &str = "7102375f41a40240dbbe8fcc4821232e0c75bc35d4113ef4e59ab6335fe361b5";
const GOLDEN_MODULE_SET: &str = "6f34a749a7bd1201aba7a40a85d21a895331e4d81d7498585265a6de8a07ff58";
const GOLDEN_ATTESTATION: &str = concat!(
    "0101",
    "7102375f41a40240dbbe8fcc4821232e0c75bc35d4113ef4e59ab6335fe361b5",
    "0101010101010101010101010101010101010101010101010101010101010101",
    "6f34a749a7bd1201aba7a40a85d21a895331e4d81d7498585265a6de8a07ff58",
);

#[test]
fn composite_digests_cover_names_and_order() {
    let m = windows_manifest();
    // Swapping two files' contents changes the module set.
    let swapped = vec![
        (name("bin/audio.dll"), d(3)),
        (name("bin/render.dll"), d(2)),
    ];
    assert_ne!(module_set_digest(&swapped), m.module_digest());
    // A renamed module changes it.
    let renamed = vec![
        (name("bin/audio2.dll"), d(2)),
        (name("bin/render.dll"), d(3)),
    ];
    assert_ne!(module_set_digest(&renamed), m.module_digest());
    // The build id and the executable's name are in the manifest id.
    let other_id = BuildManifest::new("build-2", m.executable.clone(), m.modules.clone()).unwrap();
    assert_ne!(other_id.manifest_digest(), m.manifest_digest());
    let other_exe =
        BuildManifest::new("build-1", (name("game2.exe"), d(1)), m.modules.clone()).unwrap();
    assert_ne!(other_exe.manifest_digest(), m.manifest_digest());
    // The module set and the manifest id are separate domains.
    let empty = BuildManifest::new("", (name("a"), d(0)), vec![]).unwrap();
    assert_ne!(empty.manifest_digest(), module_set_digest(&[]));
}

#[test]
fn manifest_refuses_names_that_are_not_package_paths() {
    let exe = (name("game.exe"), d(1));
    for bad in [
        "", "/abs", "a\\b", "a//b", "a/", "./a", "a/../b", "..", "C:/x", "c:x", "nul\0",
    ] {
        let got = BuildManifest::new("b", exe.clone(), vec![(name(bad), d(2))]);
        assert!(
            matches!(got, Err(ManifestError::BadName { .. })),
            "{bad:?} gave {got:?}"
        );
        let got = BuildManifest::new("b", (name(bad), d(2)), vec![]);
        assert!(
            matches!(got, Err(ManifestError::BadName { .. })),
            "exe {bad:?}"
        );
    }
    // Ordinary names, including ones with dots and spaces, pass.
    BuildManifest::new(
        "b",
        exe,
        vec![
            (name("Contents/Frameworks/a b.dylib"), d(2)),
            (name("x.y.z"), d(3)),
        ],
    )
    .unwrap();
}

#[test]
fn manifest_refuses_unsorted_and_duplicate_modules() {
    let exe = (name("game.exe"), d(1));
    let unsorted = vec![(name("b.dll"), d(2)), (name("a.dll"), d(3))];
    assert_eq!(
        BuildManifest::new("b", exe.clone(), unsorted),
        Err(ManifestError::Unsorted(name("a.dll")))
    );
    let duplicate = vec![(name("a.dll"), d(2)), (name("a.dll"), d(3))];
    assert_eq!(
        BuildManifest::new("b", exe.clone(), duplicate),
        Err(ManifestError::Duplicate(name("a.dll")))
    );
    let exe_twice = vec![(name("game.exe"), d(1))];
    assert_eq!(
        BuildManifest::new("b", exe.clone(), exe_twice),
        Err(ManifestError::Duplicate(name("game.exe")))
    );
    // Sorted by bytes, not case-folded: "B" < "a".
    BuildManifest::new("b", exe, vec![(name("B.dll"), d(2)), (name("a.dll"), d(3))]).unwrap();
}

#[test]
fn manifest_ron_round_trips_and_lf_and_crlf_give_one_id() {
    let m = windows_manifest();
    let text = m.to_ron().unwrap();
    assert!(
        text.contains(&d(2).to_hex()),
        "digests are hex in RON:\n{text}"
    );
    let lf = BuildManifest::from_ron(&text).unwrap();
    assert_eq!(lf, m);
    let crlf_text = text.replace('\n', "\r\n");
    assert_ne!(crlf_text, text);
    let crlf = BuildManifest::from_ron(&crlf_text).unwrap();
    assert_eq!(crlf.manifest_digest(), lf.manifest_digest());
}

#[test]
fn manifest_from_ron_refuses_a_newer_version_before_the_body() {
    let text = format!(
        "(version: {}, build_id: 7, nonsense: [)",
        BUILD_MANIFEST_VERSION + 1
    );
    // The body would not parse; the version is refused first.
    let text = text.replace("[)", "\"x\")");
    assert_eq!(
        BuildManifest::from_ron(&text),
        Err(ManifestError::Newer(BUILD_MANIFEST_VERSION + 1))
    );
    let mut m = windows_manifest();
    m.version = BUILD_MANIFEST_VERSION + 1;
    assert_eq!(
        m.check(),
        Err(ManifestError::Newer(BUILD_MANIFEST_VERSION + 1))
    );
    // Version 0 is not a version this reader reads either.
    m.version = 0;
    assert_eq!(m.check(), Err(ManifestError::Unsupported(0)));
    let text = m.to_ron().unwrap();
    assert_eq!(
        BuildManifest::from_ron(&text),
        Err(ManifestError::Unsupported(0))
    );
}

#[test]
fn manifest_from_ron_checks_the_body() {
    let mut m = windows_manifest();
    m.modules.reverse();
    // to_ron writes what it is given; from_ron refuses it.
    let text = m.to_ron().unwrap();
    assert!(matches!(
        BuildManifest::from_ron(&text),
        Err(ManifestError::Unsorted(_))
    ));
}

// ---- wire ----

#[test]
fn attestation_round_trips_and_its_bytes_are_pinned() {
    let a = honest(&windows_manifest());
    let bytes = a.encode();
    assert_eq!(bytes.len(), ATTESTATION_LEN);
    assert_eq!(bytes[0], 1);
    assert_eq!(bytes[1], 1);
    assert_eq!(Attestation::decode(&bytes), Ok(a));
    assert_eq!(hex(&bytes), GOLDEN_ATTESTATION);
    let mut dev_bytes = dev().encode();
    assert_eq!(dev_bytes[1], 0);
    assert_eq!(Attestation::decode(&dev_bytes), Ok(dev()));
    dev_bytes[1] = 2;
    assert_eq!(Attestation::decode(&dev_bytes), Err(WireError::Stamp(2)));
    dev_bytes[1] = 255;
    assert_eq!(Attestation::decode(&dev_bytes), Err(WireError::Stamp(255)));
}

#[test]
fn attestation_decode_reads_the_version_before_the_length() {
    assert_eq!(
        Attestation::decode(&[]),
        Err(WireError::UnsupportedVersion(None))
    );
    // A short or long input of another version is a version error, not a length error.
    assert_eq!(
        Attestation::decode(&[2]),
        Err(WireError::UnsupportedVersion(Some(2)))
    );
    assert_eq!(
        Attestation::decode(&[0; 99]),
        Err(WireError::UnsupportedVersion(Some(0)))
    );
    let full = honest(&windows_manifest()).encode();
    let mut long = full.to_vec();
    long.push(0);
    for len in (1..ATTESTATION_LEN).chain([ATTESTATION_LEN + 1]) {
        let input = if len <= ATTESTATION_LEN {
            &full[..len]
        } else {
            &long[..]
        };
        assert_eq!(
            Attestation::decode(input),
            Err(WireError::Length {
                got: len,
                want: ATTESTATION_LEN
            }),
            "length {len}"
        );
    }
}

#[test]
fn heartbeat_round_trips_and_refuses_bad_bytes() {
    let h = Heartbeat { seq: 0x0102_0304 };
    let bytes = h.encode();
    assert_eq!(bytes, [1, 4, 3, 2, 1]);
    assert_eq!(bytes.len(), HEARTBEAT_LEN);
    assert_eq!(Heartbeat::decode(&bytes), Ok(h));
    assert_eq!(
        Heartbeat::decode(&[]),
        Err(WireError::UnsupportedVersion(None))
    );
    assert_eq!(
        Heartbeat::decode(&[9, 0, 0, 0, 0]),
        Err(WireError::UnsupportedVersion(Some(9)))
    );
    for len in [1, 2, 3, 4, 6] {
        let mut input = vec![1u8; len];
        input[0] = 1;
        assert_eq!(
            Heartbeat::decode(&input),
            Err(WireError::Length { got: len, want: 5 })
        );
    }
}

#[test]
fn random_bytes_never_panic() {
    // A fixed LCG, so the run is the same everywhere.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) as u8
    };
    for round in 0..4096 {
        let len = round % 130;
        let mut bytes: Vec<u8> = (0..len).map(|_| next()).collect();
        if round % 2 == 0 && !bytes.is_empty() {
            bytes[0] = 1;
        }
        let _ = Attestation::decode(&bytes);
        let _ = Heartbeat::decode(&bytes);
    }
}

// ---- the monitor: attestations ----

#[test]
fn a_matching_build_is_ok_and_recorded_signed() {
    let mut m = monitor(true);
    let v = attest_at(&mut m, A, &honest(&windows_manifest()));
    assert_eq!(v.outcome, IntegrityOutcome::Ok);
    assert_eq!(v.stamp, Some(IntegrityStamp::Signed));
    assert!(!v.disconnect);
    assert_eq!(v.event, None);
    assert_eq!(m.stamp(A), Some(IntegrityStamp::Signed));
}

#[test]
fn two_platform_manifests_in_one_set_are_both_ok() {
    let mut m = monitor(true);
    assert_eq!(m.accepted().len(), 2);
    assert_eq!(
        attest_at(&mut m, A, &honest(&windows_manifest())).outcome,
        IntegrityOutcome::Ok
    );
    assert_eq!(
        attest_at(&mut m, B, &honest(&linux_manifest())).outcome,
        IntegrityOutcome::Ok
    );
}

#[test]
fn tampered_missing_extra_and_unknown_builds_mismatch() {
    let w = windows_manifest();
    let mut tampered_exe = honest(&w);
    tampered_exe.executable = d(9);
    let mut tampered_module = honest(&w);
    tampered_module.modules = module_set_digest(&[
        (name("bin/audio.dll"), d(9)),
        (name("bin/render.dll"), d(3)),
    ]);
    let mut missing_module = honest(&w);
    missing_module.modules = module_set_digest(&[
        (name("bin/audio.dll"), BuildDigest::MISSING),
        (name("bin/render.dll"), d(3)),
    ]);
    let mut extra_module = honest(&w);
    extra_module.modules = module_set_digest(&[
        (name("bin/audio.dll"), d(2)),
        (name("bin/extra.dll"), d(8)),
        (name("bin/render.dll"), d(3)),
    ]);
    let mut other_manifest = honest(&w);
    other_manifest.manifest = d(7);
    // Mixing platforms: the Linux executable against the Windows manifest.
    let mut mixed = honest(&w);
    mixed.executable = linux_manifest().executable.1;

    for (label, a, code, severity) in [
        ("exe", tampered_exe, EXECUTABLE, Severity::Review),
        ("module", tampered_module, MODULES, Severity::Review),
        ("missing", missing_module, MODULES, Severity::Review),
        ("extra", extra_module, MODULES, Severity::Review),
        ("unknown", other_manifest, UNKNOWN_MANIFEST, Severity::Info),
        ("mixed", mixed, EXECUTABLE, Severity::Review),
    ] {
        for required in [true, false] {
            let mut m = monitor(required);
            let v = attest_at(&mut m, A, &a);
            assert_eq!(v.outcome, IntegrityOutcome::Mismatch(code), "{label}");
            assert_eq!(
                v.stamp, None,
                "{label}: a mismatch is never recorded signed"
            );
            assert_eq!(v.disconnect, required, "{label}");
            let e = v.event.expect(label);
            assert_eq!(e.kind, ViolationKind::Integrity);
            assert_eq!(e.severity, severity, "{label}");
            assert_eq!(e.detail.code, code);
            assert_eq!(e.subject, A);
            assert_eq!(e.at_tick, 5);
        }
    }
}

#[test]
fn a_dev_build_is_refused_without_tools() {
    // Required on: refused and disconnected.
    let mut m = monitor(true);
    let v = attest_at(&mut m, A, &dev());
    assert_eq!(v.outcome, IntegrityOutcome::DevRefused);
    assert!(v.disconnect);
    assert_eq!(v.stamp, Some(IntegrityStamp::Dev));
    let e = v.event.unwrap();
    assert_eq!((e.severity, e.detail.code), (Severity::Info, DEV_REFUSED));
    // Required off: kept, and recorded as dev (unranked).
    let mut m = monitor(false);
    let v = attest_at(&mut m, A, &dev());
    assert_eq!(v.outcome, IntegrityOutcome::DevRefused);
    assert!(!v.disconnect);
    assert_eq!(m.stamp(A), Some(IntegrityStamp::Dev));
}

#[cfg(feature = "tools")]
#[test]
fn a_dev_build_is_never_disconnected_where_tools_accept_it() {
    for required in [true, false] {
        let mut p = policy(required);
        p.accept_dev = true;
        let accepted = AcceptedManifests::from_manifests(&[windows_manifest()]).unwrap();
        let mut m = IntegrityMonitor::new(p, accepted);
        let v = attest_at(&mut m, A, &dev());
        assert_eq!(v.outcome, IntegrityOutcome::DevAccepted);
        assert!(!v.disconnect);
        assert_eq!(v.event, None);
        assert_eq!(v.stamp, Some(IntegrityStamp::Dev));
        // A signed build still checks as usual there.
        let mut bad = honest(&windows_manifest());
        bad.executable = d(9);
        assert_eq!(attest_at(&mut m, B, &bad).disconnect, required);
    }
}

#[cfg(feature = "tools")]
#[test]
fn accept_dev_is_off_unless_the_host_sets_it() {
    let settings = AntiCheatSettings {
        integrity_required: true,
        ..AntiCheatSettings::default()
    };
    assert!(!IntegrityPolicy::from_settings(&settings).accept_dev);
    assert!(!IntegrityPolicy::default().accept_dev);
}

#[test]
fn a_second_attestation_is_ignored_and_counted() {
    // Dev, then Signed: still dev.
    let mut m = monitor(false);
    attest_at(&mut m, A, &dev());
    let v = m.attest(A, &honest(&windows_manifest()), 6, 2_000).unwrap();
    assert_eq!(v.outcome, IntegrityOutcome::DevRefused);
    assert_eq!(v.stamp, Some(IntegrityStamp::Dev));
    assert_eq!(v.event, None, "the first verdict's event is not repeated");
    assert_eq!(m.stamp(A), Some(IntegrityStamp::Dev));
    // Signed, then Dev: still signed.
    let mut m = monitor(true);
    attest_at(&mut m, A, &honest(&windows_manifest()));
    let v = m.attest(A, &dev(), 6, 2_000).unwrap();
    assert_eq!(v.outcome, IntegrityOutcome::Ok);
    assert!(!v.disconnect);
    // A mismatch cannot be retried into a pass.
    let mut bad = honest(&windows_manifest());
    bad.executable = d(9);
    attest_at(&mut m, B, &bad);
    let v = m.attest(B, &honest(&windows_manifest()), 6, 2_000).unwrap();
    assert_eq!(v.outcome, IntegrityOutcome::Mismatch(EXECUTABLE));
    assert!(v.disconnect);
    assert_eq!(m.stamp(B), None);
    assert_eq!(m.counts().repeat_attestations, 2);
}

#[test]
fn settings_build_the_policy() {
    let settings = AntiCheatSettings {
        integrity_required: true,
        heartbeat_s: 5,
        ..AntiCheatSettings::default()
    };
    let p = IntegrityPolicy::from_settings(&settings);
    assert!(p.required);
    assert_eq!(p.window_ms(), 10_000);
    assert!(!IntegrityPolicy::default().required);
    assert_eq!(IntegrityPolicy::default().window_ms(), WINDOW);
}

// ---- the monitor: liveness ----

#[test]
fn a_connection_that_never_attests_is_reported_once_at_the_window() {
    let mut m = monitor(true);
    m.connect(A, 1_000);
    assert!(m.poll(1, 1_000 + WINDOW - 1).is_empty(), "1 ms early");
    let found = m.poll(2, 1_000 + WINDOW);
    assert_eq!(found.len(), 1);
    let v = &found[0];
    assert_eq!(v.subject, A);
    assert_eq!(v.outcome, IntegrityOutcome::NotAttested);
    assert!(v.disconnect);
    assert_eq!(v.stamp, None);
    let e = v.event.as_ref().unwrap();
    assert_eq!(
        (e.severity, e.detail.code, e.at_tick),
        (Severity::Info, NOT_ATTESTED, 2)
    );
    assert_eq!((e.detail.observed, e.detail.limit), (60.0, 60.0));
    // Reported once, not on every poll.
    assert!(m.poll(3, 1_000 + 5 * WINDOW).is_empty());
    // Heartbeats before an attestation are ignored and do not re-arm or excuse it.
    m.heartbeat(A, &Heartbeat { seq: 1 }, 2_000);
    assert_eq!(m.counts().ignored_heartbeats, 1);
    // Not disconnected when integrity is not required.
    let mut m = monitor(false);
    m.connect(A, 0);
    let found = m.poll(1, WINDOW);
    assert_eq!(found[0].outcome, IntegrityOutcome::NotAttested);
    assert!(!found[0].disconnect);
}

#[test]
fn a_stopped_heartbeat_is_reported_once_at_the_window_and_rearmed_by_a_beat() {
    let mut m = monitor(true);
    m.connect(A, 0);
    m.attest(A, &honest(&windows_manifest()), 1, 1_000);
    // The attestation counts as alive: nothing until 1 s + 60 s.
    assert!(m.poll(2, 1_000 + WINDOW - 1).is_empty());
    m.heartbeat(A, &Heartbeat { seq: 1 }, 30_000);
    assert!(m.poll(3, 30_000 + WINDOW - 1).is_empty(), "1 ms early");
    let found = m.poll(4, 30_000 + WINDOW);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].outcome, IntegrityOutcome::HeartbeatStopped);
    assert_eq!(found[0].stamp, Some(IntegrityStamp::Signed));
    assert!(found[0].disconnect);
    let e = found[0].event.as_ref().unwrap();
    assert_eq!(
        (e.severity, e.detail.code),
        (Severity::Info, HEARTBEAT_STOPPED)
    );
    assert_eq!(e.detail.limit, 60.0);
    assert_eq!(e.detail.observed, 60.0);
    assert!(m.poll(5, 30_000 + 3 * WINDOW).is_empty(), "once per stop");
    // A later heartbeat re-arms it.
    m.heartbeat(A, &Heartbeat { seq: 2 }, 200_000);
    assert!(m.poll(6, 200_000 + WINDOW - 1).is_empty());
    let found = m.poll(7, 200_000 + WINDOW + 500);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].event.as_ref().unwrap().detail.observed, 60.5);
}

#[test]
fn a_heartbeat_whose_seq_does_not_increase_is_ignored() {
    let mut m = monitor(true);
    m.connect(A, 0);
    m.attest(A, &honest(&windows_manifest()), 1, 0);
    m.heartbeat(A, &Heartbeat { seq: 5 }, 10_000);
    m.heartbeat(A, &Heartbeat { seq: 5 }, 50_000);
    m.heartbeat(A, &Heartbeat { seq: 4 }, 50_000);
    // seq 0 is "no heartbeat yet" and never accepted.
    let mut fresh = monitor(true);
    fresh.connect(B, 0);
    fresh.attest(B, &honest(&windows_manifest()), 1, 0);
    fresh.heartbeat(B, &Heartbeat { seq: 0 }, 10_000);
    assert_eq!(fresh.counts().ignored_heartbeats, 1);
    assert_eq!(m.counts().ignored_heartbeats, 2);
    // Alive from 10 s, not from 50 s.
    assert_eq!(m.poll(2, 10_000 + WINDOW).len(), 1);
    // Unknown connections are ignored too.
    m.heartbeat(B, &Heartbeat { seq: 1 }, 1);
    assert_eq!(m.counts().ignored_heartbeats, 3);
}

#[test]
fn disconnect_then_a_reused_id_starts_unattested() {
    let mut m = monitor(true);
    attest_at(&mut m, A, &honest(&windows_manifest()));
    assert_eq!(m.counts().connections, 1);
    m.disconnect(A);
    assert_eq!(m.counts().connections, 0);
    assert_eq!(m.stamp(A), None);
    m.connect(A, 100_000);
    assert_eq!(m.stamp(A), None);
    assert_eq!(m.outcome(A), None);
    let found = m.poll(1, 100_000 + WINDOW);
    assert_eq!(found[0].outcome, IntegrityOutcome::NotAttested);
    // Its new attestation is judged afresh.
    let v = m.attest(A, &dev(), 2, 200_000).unwrap();
    assert_eq!(v.outcome, IntegrityOutcome::DevRefused);
}

#[test]
fn a_server_stall_does_not_flag_everyone() {
    let mut m = monitor(true);
    let subjects: Vec<SubjectId> = (0..16).map(SubjectId::Connection).collect();
    for &s in &subjects {
        m.connect(s, 0);
        m.attest(s, &honest(&windows_manifest()), 1, 0);
        m.heartbeat(s, &Heartbeat { seq: 1 }, 30_000);
    }
    // The server stalls for 90 s. Every client kept beating; the beats wait in the backlog
    // and arrive together.
    let now = 30_000 + 90_000;
    let backlog: Vec<(SubjectId, Heartbeat)> = subjects
        .iter()
        .flat_map(|&s| [(s, Heartbeat { seq: 2 }), (s, Heartbeat { seq: 3 })])
        .collect();
    assert!(m.step(backlog, 2, now).is_empty());
    // A client whose provider really stopped is still caught.
    let rest: Vec<(SubjectId, Heartbeat)> = subjects[1..]
        .iter()
        .map(|&s| (s, Heartbeat { seq: 4 }))
        .collect();
    let found = m.step(rest, 3, now + WINDOW);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject, subjects[0]);
}

#[test]
fn an_attestation_after_disconnect_is_ignored() {
    let mut m = monitor(true);
    // Never connected.
    assert_eq!(m.attest(A, &honest(&windows_manifest()), 1, 5_000), None);
    // Connected, then gone, with its attestation still queued.
    m.connect(B, 0);
    m.disconnect(B);
    assert_eq!(m.attest(B, &dev(), 2, 6_000), None);
    assert_eq!(m.counts().unknown_attestations, 2);
    assert_eq!(m.counts().connections, 0);
    assert_eq!((m.stamp(A), m.stamp(B)), (None, None));
    // Nothing is tracked, so nothing is reported later.
    assert!(m.poll(3, 6_000 + 10 * WINDOW).is_empty());
}

#[test]
fn accepted_manifests_are_checked() {
    let mut bad = windows_manifest();
    bad.version = 99;
    assert_eq!(
        AcceptedManifests::new().insert(&bad),
        Err(ManifestError::Newer(99))
    );
    let mut bad = windows_manifest();
    bad.executable.0 = name("/abs/game.exe");
    assert!(matches!(
        AcceptedManifests::from_manifests(&[linux_manifest(), bad]),
        Err(ManifestError::BadName { .. })
    ));
    let mut set = AcceptedManifests::new();
    let id = set.insert(&windows_manifest()).unwrap();
    assert_eq!(id, windows_manifest().manifest_digest());
    assert!(set.contains(&id));
    assert!(set.remove(&id));
    assert!(set.is_empty());
}

// ---- severity and the case book ----

#[test]
fn no_integrity_event_restricts_or_queues_enforcement() {
    let mut events = Vec::new();
    let w = windows_manifest();
    let mut bad_exe = honest(&w);
    bad_exe.executable = d(9);
    let mut bad_modules = honest(&w);
    bad_modules.modules = d(9);
    let mut unknown = honest(&w);
    unknown.manifest = d(9);
    for (i, a) in [honest(&w), bad_exe, bad_modules, unknown, dev()]
        .iter()
        .enumerate()
    {
        let mut m = monitor(true);
        let s = SubjectId::Connection(i as u32);
        events.extend(attest_at(&mut m, s, a).event);
        m.heartbeat(s, &Heartbeat { seq: 1 }, 2_000);
        events.extend(
            m.poll(2, 2_000 + WINDOW)
                .into_iter()
                .filter_map(|v| v.event),
        );
    }
    let mut m = monitor(true);
    m.connect(B, 0);
    events.extend(m.poll(1, WINDOW).into_iter().filter_map(|v| v.event));
    let codes: Vec<u16> = events.iter().map(|e| e.detail.code).collect();
    for code in [
        EXECUTABLE,
        MODULES,
        UNKNOWN_MANIFEST,
        DEV_REFUSED,
        NOT_ATTESTED,
        HEARTBEAT_STOPPED,
    ] {
        assert!(codes.contains(&code), "code {code} covered: {codes:?}");
    }
    let mut book = CaseBook::new(CasePolicy {
        model_threshold: 0.97,
        auto_restrict: true,
    });
    for e in events {
        assert_eq!(e.kind, ViolationKind::Integrity);
        assert_ne!(e.severity, Severity::Restrict, "{e:?}");
        assert!(e.detail.observed.is_finite() && e.detail.limit.is_finite());
        book.record(MATCH, e);
    }
    assert!(book.take_enforcement().is_empty());
    assert!(!ViolationKind::Integrity.auto_restrictable());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

mod accepted_files {
    use euc_anticheat::integrity::{AcceptedError, AcceptedManifests, BuildDigest, BuildManifest};

    fn manifest(build: &str) -> String {
        BuildManifest::new(
            build,
            ("game".to_owned(), BuildDigest::of(build.as_bytes())),
            vec![("lib/a.so".to_owned(), BuildDigest::of(b"a"))],
        )
        .unwrap()
        .to_ron()
        .unwrap()
    }

    fn file(name: &str, text: &str) -> (String, String) {
        (name.to_owned(), text.to_owned())
    }

    #[test]
    fn two_builds_load_and_an_empty_set_is_refused() {
        let set = AcceptedManifests::from_ron_files(vec![
            file("b.ron", &manifest("new")),
            file("a.ron", &manifest("old")),
        ])
        .unwrap();
        assert_eq!(set.len(), 2);
        let ids = set.ids();
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            AcceptedManifests::from_ron_files(Vec::new()),
            Err(AcceptedError::Empty)
        );
    }

    #[test]
    fn a_malformed_file_is_named_whatever_the_read_order() {
        for files in [
            vec![
                file("z.ron", "("),
                file("m.ron", "nope"),
                file("a.ron", &manifest("1")),
            ],
            vec![
                file("a.ron", &manifest("1")),
                file("z.ron", "("),
                file("m.ron", "nope"),
            ],
        ] {
            match AcceptedManifests::from_ron_files(files) {
                Err(AcceptedError::Malformed { file, .. }) => assert_eq!(file, "m.ron"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_duplicate_by_name_or_by_manifest_is_refused() {
        let err = AcceptedManifests::from_ron_files(vec![
            file("a.ron", &manifest("1")),
            file("a.ron", &manifest("2")),
        ])
        .unwrap_err();
        assert_eq!(
            err,
            AcceptedError::DuplicateFile {
                file: "a.ron".into()
            }
        );
        let err = AcceptedManifests::from_ron_files(vec![
            file("c.ron", &manifest("1")),
            file("b.ron", &manifest("1")),
        ])
        .unwrap_err();
        match err {
            AcceptedError::DuplicateManifest { file, first, .. } => {
                assert_eq!((file.as_str(), first.as_str()), ("c.ron", "b.ron"));
            }
            other => panic!("{other:?}"),
        }
    }
}
