//! PKG-07: the release checklists, how a row binds to its gate, sign-offs and waivers, and the
//! report on one build. Every package, gate report and sign-off here is made by the test.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use euc_package::archive::write_archive;
use euc_package::cert::{
    gate_ids, people, CertBuild, CertKind, CertPlatform, CertReport, CertStatus, CertVerdict,
    Checklist, Decision, GateEvidence, SignOff, CERT_DIR, CERT_REPORT_JSON, CERT_REPORT_MARKDOWN,
};
use euc_package::codesign::CodeSignConfig;
use euc_package::notices::Notices;
use euc_package::pack::{PackRequest, Packager};
use euc_package::server_image::{
    build_server_image, LinkedCrate, ServerImageInput, DESCRIPTOR_FILE,
};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::web::{pack_web, WasmOpt, WebPackRequest};
use euc_package::{
    Arch, BuildId, Digest, KeyKind, PackageError, PcOs, PcStore, PlatformTarget, PublicKey,
};

/// A stand-in for an engine commit.
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// The build key the evaluator's tests use.
const KEY: &str = "00000000000000000000000000001234";

/// A folder of its own per call, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "euc-package-cert-{}-{name}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl std::ops::Deref for Temp {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// The repository this crate is in.
fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap()
}

fn committed() -> Vec<Checklist> {
    ["pc", "dedicated-server", "web"]
        .iter()
        .map(|name| {
            let path = repository().join(CERT_DIR).join(format!("{name}.ron"));
            let (list, outside) = Checklist::load(&path, &repository()).unwrap();
            assert!(!outside);
            assert_eq!(list.platform.as_str(), *name);
            list
        })
        .collect()
}

fn gates() -> BTreeSet<String> {
    ["gate.a", "gate.b"].map(String::from).into()
}

/// A web checklist: gate.a (never waivable), gate.b, and two manual rows, one never waivable.
const LIST: &str = r#"(
    platform: Web,
    items: [
        (id: "T-04", owner: "qa-lead", kind: Manual, text: "Four.", waivable: false),
        (id: "T-01", owner: "security", kind: Auto(gate: "gate.a"), text: "One.",
         evidence: "a test", waivable: false),
        (id: "T-02", owner: "qa-lead", kind: Auto(gate: "gate.b"), text: "Two.", evidence: "a test"),
        (id: "T-03", owner: "qa-lead", kind: Manual, text: "Three."),
    ],
)"#;

fn list() -> Checklist {
    Checklist::parse(LIST).unwrap()
}

/// A gate report's JSON with these results, and `edit` applied.
fn gate_report(results: &[(&str, &str)], edit: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
    let rows: Vec<serde_json::Value> = results
        .iter()
        .map(|(gate, outcome)| {
            serde_json::json!({ "gate": gate, "outcome": outcome, "detail": format!("{outcome} | why") })
        })
        .collect();
    let mut report = serde_json::json!({
        "schema": "euc_verify.gate_report.v1",
        "run_id": "R-1",
        "suite": { "whole_workspace": true },
        "build": { "commit": COMMIT, "dirty": false },
        "results": rows,
    });
    edit(&mut report);
    serde_json::to_vec(&report).unwrap()
}

fn evidence(results: &[(&str, &str)]) -> GateEvidence {
    GateEvidence::read("report.json", &gate_report(results, |_| {}), COMMIT).unwrap()
}

fn green() -> GateEvidence {
    evidence(&[("gate.a", "pass"), ("gate.b", "pass")])
}

fn sign(item: &str, decision: Decision, note: &str) -> SignOff {
    SignOff {
        item: item.into(),
        build: KEY.into(),
        by: "Ada".into(),
        date: "2027-01-31".into(),
        decision,
        note: note.into(),
    }
}

fn build() -> CertBuild {
    CertBuild {
        platform: CertPlatform::Web,
        key: KEY.into(),
        engine_commit: COMMIT.into(),
    }
}

fn judge(evidence: &[GateEvidence], signoffs: &[SignOff]) -> Result<CertReport, PackageError> {
    CertReport::evaluate(
        build(),
        &[list()],
        false,
        &gates(),
        evidence,
        signoffs,
        &BTreeMap::new(),
    )
}

fn row(report: &CertReport, id: &str) -> (CertStatus, String) {
    let row = report.items.iter().find(|row| row.item.id == id).unwrap();
    (row.status, row.detail.clone())
}

/// The error of a refusal, which must contain every one of `parts`.
#[track_caller]
fn refused<T: std::fmt::Debug>(result: Result<T, PackageError>, parts: &[&str]) {
    let err = result.unwrap_err().to_string();
    for part in parts {
        assert!(err.contains(part), "{part:?} is not in: {err}");
    }
}

#[test]
fn the_committed_checklists_check_against_the_real_gates() {
    let gates = gate_ids(&repository()).unwrap();
    assert!(gates.contains("gate.unit"), "{gates:?}");
    let lists = committed();
    for list in &lists {
        list.check(&gates).unwrap();
    }
    assert_eq!(lists.iter().map(|list| list.items.len()).sum::<usize>(), 34);
    // No other file is in the folder: a checklist nothing reads would look like a check.
    let files = std::fs::read_dir(repository().join(CERT_DIR)).unwrap();
    assert_eq!(files.count(), 3);
    people(&repository()).unwrap();
}

#[test]
fn the_committed_checklists_name_no_vendor_clause() {
    for list in committed() {
        let prefix = match list.platform.as_str() {
            "pc" => "EUC-PC-",
            "dedicated-server" => "EUC-SRV-",
            _ => "EUC-WEB-",
        };
        for item in list.items {
            assert_eq!(item.clause, None, "{}", item.id);
            let number = item.id.strip_prefix(prefix).unwrap_or_default();
            assert!(
                number.len() == 2 && number.bytes().all(|b| b.is_ascii_digit()),
                "{}",
                item.id
            );
        }
    }
}

#[test]
fn an_unknown_gate_fails_the_checklist() {
    let only_a: BTreeSet<String> = ["gate.a".to_string()].into();
    refused(list().check(&only_a), &["T-02", "gate.b"]);
    // No wildcard, no prefix, no alias.
    let near: BTreeSet<String> = ["gate.*", "gate.a2", "a", "gate.b"]
        .map(String::from)
        .into();
    refused(list().check(&near), &["T-01", "gate.a"]);
    // The report command writes nothing for it, whatever the evidence or a waiver says.
    refused(
        CertReport::evaluate(
            build(),
            &[list()],
            false,
            &only_a,
            &[green()],
            &[sign("T-02", Decision::Waived, "a reason")],
            &BTreeMap::new(),
        ),
        &["T-02", "gate.b"],
    );
    // Every problem is named, not the first alone.
    let bad = Checklist::parse(
        r#"(platform: Web, items: [
            (id: "T-01", owner: "a", kind: Auto(gate: "gate.x"), text: "One.", evidence: "e"),
            (id: "T-01", owner: "a", kind: Manual, text: "Again."),
            (id: "T-02", owner: "a", kind: Auto(gate: "gate.a"), text: "No evidence."),
            (id: "T-03", owner: " ", kind: Manual, text: ""),
        ])"#,
    )
    .unwrap();
    refused(
        bad.check(&gates()),
        &[
            "gate.x",
            "T-01: two rows",
            "T-02: an Auto row",
            "T-03: it does not say",
            "T-03: it has no owner",
        ],
    );
    let empty = Checklist::parse("(platform: Web, items: [])").unwrap();
    refused(empty.check(&gates()), &["no rows"]);
    // An Auto row without a gate, or a field nobody knows, does not read.
    for text in [
        r#"(platform: Web, items: [(id: "T", owner: "a", kind: Auto, text: "t")])"#,
        r#"(platform: Web, items: [(id: "T", owner: "a", kind: Manual, text: "t", gate: "gate.a")])"#,
    ] {
        assert!(Checklist::parse(text).is_err(), "{text}");
    }
}

#[test]
fn a_gate_that_did_not_run_fails_the_report() {
    for given in [vec![], vec![evidence(&[("gate.a", "pass")])]] {
        let report = judge(&given, &[]).unwrap();
        assert_eq!(
            row(&report, "T-02"),
            (CertStatus::Fail, "gate.b did not run".into())
        );
        assert_eq!(report.verdict, CertVerdict::Blocked);
        refused(
            judge(&given, &[sign("T-02", Decision::Waived, "a reason")]),
            &["T-02", "did not run", "absence"],
        );
    }
}

#[test]
fn a_skipped_gate_fails_the_report() {
    let given = [evidence(&[("gate.a", "pass"), ("gate.b", "skipped")])];
    let report = judge(&given, &[]).unwrap();
    assert_eq!(
        row(&report, "T-02"),
        (CertStatus::Fail, "gate.b was skipped: skipped | why".into())
    );
    refused(
        judge(&given, &[sign("T-02", Decision::Waived, "a reason")]),
        &["T-02", "skipped", "absence"],
    );
}

#[test]
fn the_worse_of_two_results_counts() {
    // Best to worst.
    let order = ["pass", "flaky", "fail", "timed_out", "skipped"];
    for (i, better) in order.iter().enumerate() {
        for worse in &order[i..] {
            let alone = judge(&[evidence(&[("gate.a", "pass"), ("gate.b", worse)])], &[]).unwrap();
            for (first, second) in [(better, worse), (worse, better)] {
                // In two reports, and twice in one.
                let two = [
                    evidence(&[("gate.a", "pass"), ("gate.b", first)]),
                    evidence(&[("gate.b", second)]),
                ];
                let one = [evidence(&[
                    ("gate.a", "pass"),
                    ("gate.b", first),
                    ("gate.b", second),
                ])];
                assert_eq!(judge(&two, &[]).unwrap().items, alone.items);
                assert_eq!(judge(&one, &[]).unwrap().items, alone.items);
            }
        }
    }
    let flaky = judge(&[evidence(&[("gate.a", "flaky")])], &[]).unwrap();
    assert_eq!(
        row(&flaky, "T-01"),
        (CertStatus::Pass, "gate.a passed on a retry".into())
    );
    // A gate under quarantine still counts, and the row says so.
    let json = gate_report(&[("gate.a", "pass")], |report| {
        report["quarantined"] = serde_json::json!([{ "gate": "gate.a", "task": "T-9" }]);
    });
    let noted = judge(&[GateEvidence::read("r", &json, COMMIT).unwrap()], &[]).unwrap();
    assert_eq!(
        row(&noted, "T-01"),
        (
            CertStatus::Pass,
            "gate.a passed; under quarantine (T-9)".into()
        )
    );
}

#[test]
fn evidence_from_another_commit_a_dirty_tree_or_part_of_the_workspace_is_refused() {
    let read = |edit: &dyn Fn(&mut serde_json::Value)| {
        GateEvidence::read("r.json", &gate_report(&[("gate.a", "pass")], edit), COMMIT)
    };
    read(&|_| {}).unwrap();
    let other = "f".repeat(40);
    refused(
        read(&|report| report["build"]["commit"] = other.clone().into()),
        &["r.json", &other, COMMIT],
    );
    refused(
        read(&|report| report["build"]["dirty"] = true.into()),
        &["uncommitted"],
    );
    refused(
        read(&|report| report["suite"]["whole_workspace"] = false.into()),
        &["part of the workspace"],
    );
    refused(
        read(&|report| report["schema"] = "euc_verify.gate_report.v2".into()),
        &["schema", "v2"],
    );
    // A field it depends on is missing, or an outcome nobody knows.
    for edit in [
        (&|r: &mut serde_json::Value| {
            r["build"].as_object_mut().unwrap().remove("dirty");
        }) as &dyn Fn(&mut serde_json::Value),
        &|r| {
            r["suite"]
                .as_object_mut()
                .unwrap()
                .remove("whole_workspace");
        },
        &|r| r["results"][0]["outcome"] = "green".into(),
    ] {
        assert!(read(edit).is_err());
    }
    // A report made outside a repository has an empty commit, which matches nothing.
    let nowhere = gate_report(&[], |report| report["build"]["commit"] = "".into());
    for commit in ["", "0123", &"g".repeat(40)] {
        refused(
            GateEvidence::read("r.json", &nowhere, commit),
            &["40 hex digits"],
        );
    }
    // Evidence read for one commit does not count for a build of another.
    let mut moved = build();
    moved.engine_commit = other;
    refused(
        CertReport::evaluate(
            moved,
            &[list()],
            false,
            &gates(),
            &[green()],
            &[],
            &BTreeMap::new(),
        ),
        &["report.json", COMMIT],
    );
}

#[test]
fn a_manual_row_waits_for_its_sign_off() {
    let report = judge(&[green()], &[]).unwrap();
    assert_eq!(row(&report, "T-03").0, CertStatus::ManualPending);
    assert_eq!(report.open_items(), 2);
    assert_eq!(report.verdict, CertVerdict::Blocked);
    assert!(matches!(
        report.require_ready(),
        Err(PackageError::CertBlocked(2))
    ));
    assert_eq!(
        report.summary(),
        format!("cert: blocked: 0 fail, 2 pending, 0 waived, 2 pass (build {KEY})")
    );

    // One of the two is not enough.
    let three = sign("T-03", Decision::Done, "");
    let report = judge(&[green()], std::slice::from_ref(&three)).unwrap();
    assert_eq!(report.verdict, CertVerdict::Blocked);
    let report = judge(
        &[green()],
        &[three.clone(), sign("T-04", Decision::Done, "all of it")],
    )
    .unwrap();
    assert_eq!(
        row(&report, "T-04"),
        (
            CertStatus::SignedOff,
            "signed off by Ada on 2027-01-31: all of it".into()
        )
    );
    assert_eq!(report.verdict, CertVerdict::Ready);
    report.require_ready().unwrap();

    // A row nobody has, two entries for one row, no name, and no date.
    refused(
        judge(&[green()], &[sign("T-99", Decision::Done, "")]),
        &["T-99", "no checklist"],
    );
    refused(
        judge(&[green()], &[three.clone(), three.clone()]),
        &["T-03: two"],
    );
    let mut nobody = three.clone();
    nobody.by = " ".into();
    refused(judge(&[green()], &[nobody]), &["names nobody"]);
    for date in ["", "31-01-2027", "2027-13-01", "2027-01-32", "2027-1-1"] {
        let mut undated = three.clone();
        undated.date = date.into();
        refused(judge(&[green()], &[undated]), &["YYYY-MM-DD"]);
    }
}

#[test]
fn a_sign_off_for_another_build_is_refused() {
    for decision in [Decision::Done, Decision::Waived] {
        let mut entry = sign("T-03", decision, "a reason");
        entry.build = "00000000000000000000000000001235".into();
        refused(
            judge(&[green()], &[entry]),
            &["T-03", "1235", KEY, "carries over"],
        );
    }
}

#[test]
fn an_auto_row_cannot_be_signed_off() {
    for outcome in ["pass", "fail"] {
        refused(
            judge(
                &[evidence(&[("gate.a", "pass"), ("gate.b", outcome)])],
                &[sign("T-02", Decision::Done, "I looked")],
            ),
            &["T-02", "Auto row passes by its gate"],
        );
    }
}

#[test]
fn a_waiver_needs_a_reason_a_result_and_a_waivable_row() {
    for outcome in ["fail", "timed_out"] {
        let given = [evidence(&[("gate.a", "pass"), ("gate.b", outcome)])];
        let report = judge(
            &given,
            &[
                sign("T-02", Decision::Waived, "known, and harmless here"),
                sign("T-03", Decision::Waived, "nobody has the hardware"),
                sign("T-04", Decision::Done, ""),
            ],
        )
        .unwrap();
        let (status, detail) = row(&report, "T-02");
        assert_eq!(status, CertStatus::Waived);
        assert!(
            detail.contains("known, and harmless here") && detail.contains(&format!("{outcome} |")),
            "{detail}"
        );
        assert_eq!(row(&report, "T-03").0, CertStatus::Waived);
        assert_eq!(report.verdict, CertVerdict::Ready);
        assert!(report.to_markdown().contains("- Waivers: 2\n"));
        refused(
            judge(&given, &[sign("T-02", Decision::Waived, "  ")]),
            &["T-02", "reason"],
        );
    }
    // A gate that passed has nothing to waive.
    refused(
        judge(&[green()], &[sign("T-02", Decision::Waived, "a reason")]),
        &["T-02", "nothing to waive"],
    );
    // Rows that cannot be waived: a gate that ran and failed, and a manual one.
    refused(
        judge(
            &[evidence(&[("gate.a", "fail"), ("gate.b", "pass")])],
            &[
                sign("T-01", Decision::Waived, "a reason"),
                sign("T-04", Decision::Waived, "a reason"),
            ],
        ),
        &["T-01: this row cannot", "T-04: this row cannot"],
    );
}

#[test]
fn only_the_role_s_people_sign_once_it_has_any() {
    let judge = |roles: &[(&str, &[&str])], by: &str| {
        let people = roles
            .iter()
            .map(|(role, names)| {
                let names = names.iter().map(|name| name.to_string()).collect();
                (role.to_string(), names)
            })
            .collect();
        let mut entry = sign("T-03", Decision::Done, "");
        entry.by = by.into();
        CertReport::evaluate(
            build(),
            &[list()],
            false,
            &gates(),
            &[green()],
            &[entry],
            &people,
        )
    };
    // While nobody holds the row's role, any named person signs.
    judge(&[], "Ada").unwrap();
    judge(&[("qa-lead", &[]), ("security", &["Grace"])], "Ada").unwrap();
    // Once someone holds it, only they do, by name in any case.
    let held: &[(&str, &[&str])] = &[("qa-lead", &["Grace"]), ("security", &["Ada"])];
    refused(judge(held, "Ada"), &["T-03", "Ada", "qa-lead"]);
    judge(held, "grace").unwrap();
    // The role in any case too, and two spellings of it share their people.
    let spelled: &[(&str, &[&str])] = &[("QA-Lead", &["Grace"]), (" qa-lead ", &["Joan"])];
    refused(judge(spelled, "Ada"), &["T-03", "Ada", "qa-lead"]);
    judge(spelled, "Grace").unwrap();
    judge(spelled, "Joan").unwrap();
    // An owner who is a person, not a role, in any case too.
    refused(judge(&[("lead", &["QA-Lead"])], "Ada"), &["T-03", "Ada"]);
}

#[test]
fn a_clause_inside_the_project_is_refused() {
    let temp = Temp::new("clause");
    let project = temp.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let text = r#"(platform: Web, items: [
        (id: "X-1", owner: "qa-lead", kind: Manual, text: "Ours.", clause: "EXAMPLE-1"),
    ])"#;
    write(&project.join("cert/more.ron"), text);
    write(&temp.join("outside.ron"), text);
    refused(
        Checklist::load(&project.join("cert/more.ron"), &project),
        &["X-1", "clause"],
    );
    refused(
        Checklist::load(&temp.join("elsewhere/../project/cert/more.ron"), &project),
        &["more.ron"],
    );
    let (list, outside) = Checklist::load(&temp.join("outside.ron"), &project).unwrap();
    assert!(outside);
    assert_eq!(list.items[0].clause.as_deref(), Some("EXAMPLE-1"));
}

/// The reports of the committed-shape list plus an outside one with a clause.
fn with_outside(outside: &str) -> Result<CertReport, PackageError> {
    CertReport::evaluate(
        build(),
        &[list(), Checklist::parse(outside).unwrap()],
        true,
        &gates(),
        &[green()],
        &[],
        &BTreeMap::new(),
    )
}

#[test]
fn a_report_with_an_outside_checklist_is_confidential_and_stays_outside() {
    let temp = Temp::new("confidential");
    let project = temp.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let report = with_outside(
        r#"(platform: Web, items: [
            (id: "X-1", owner: "qa-lead", kind: Manual, text: "Ours.", clause: "EXAMPLE-1"),
        ])"#,
    )
    .unwrap();
    assert!(report.confidential);
    let markdown = report.to_markdown();
    assert!(
        markdown.lines().next().unwrap().contains("Confidential"),
        "{markdown}"
    );
    assert!(markdown.contains("EXAMPLE-1"));
    let json: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
    assert_eq!(json["confidential"], true);
    assert_eq!(json["items"][4]["clause"], "EXAMPLE-1");
    for inside in [
        project.join("out"),
        project.clone(),
        temp.join("x/../project/out"),
    ] {
        refused(report.write(&inside, &project), &["outside"]);
    }
    assert_eq!(std::fs::read_dir(&project).unwrap().count(), 0);
    report.write(&temp.join("out"), &project).unwrap();
    assert!(temp.join("out").join(CERT_REPORT_JSON).is_file());

    // A link into the project, then a folder that is not there yet: the system would make it and
    // land in the project.
    #[cfg(unix)]
    {
        std::fs::create_dir_all(temp.join("linked/project")).unwrap();
        let project = temp.join("linked/project");
        std::fs::create_dir_all(project.join("sub")).unwrap();
        std::os::unix::fs::symlink(project.join("sub"), temp.join("link")).unwrap();
        let inside = temp.join("link/../new/../out");
        refused(report.write(&inside, &project), &["outside"]);
        assert!(!project.join("out").exists());
    }

    // One without an outside file says nothing of the kind and may go in the project.
    let open = judge(&[green()], &[]).unwrap();
    assert!(!open.confidential && !open.to_markdown().contains("Confidential"));
    open.write(&project.join("out"), &project).unwrap();
}

#[test]
fn an_outside_checklist_cannot_replace_a_row() {
    refused(
        with_outside(
            r#"(platform: Web, items: [
                (id: "T-01", owner: "me", kind: Manual, text: "Easier."),
                (id: "X-1", owner: "me", kind: Manual, text: "Fine."),
            ])"#,
        ),
        &["T-01", "never replaces"],
    );
    refused(
        with_outside(
            r#"(platform: Pc, items: [(id: "X-1", owner: "me", kind: Manual, text: "PC.")])"#,
        ),
        &["pc", "web"],
    );
    let added = with_outside(
        r#"(platform: Web, items: [(id: "X-1", owner: "me", kind: Manual, text: "More.")])"#,
    )
    .unwrap();
    assert_eq!(added.items.len(), 5);
    refused(
        CertReport::evaluate(build(), &[], false, &gates(), &[], &[], &BTreeMap::new()),
        &["no checklist"],
    );
}

#[test]
fn the_same_inputs_give_the_same_report() {
    let make = || {
        judge(
            &[evidence(&[("gate.a", "pass"), ("gate.b", "fail")])],
            &[sign("T-04", Decision::Done, "seen")],
        )
        .unwrap()
    };
    let (a, b) = (make(), make());
    assert_eq!(a.to_json(), b.to_json());
    assert_eq!(a.to_markdown(), b.to_markdown());
    let ids: Vec<&str> = a.items.iter().map(|row| row.item.id.as_str()).collect();
    assert_eq!(ids, ["T-01", "T-02", "T-03", "T-04"]);

    let json: serde_json::Value = serde_json::from_str(&a.to_json()).unwrap();
    assert_eq!(json["schema"], "euc_package.cert_report.v1");
    assert_eq!(json["verdict"], "blocked");
    assert_eq!(json["items"][0]["gate"], "gate.a");
    assert_eq!(json["evidence"][0]["run_id"], "R-1");
    let bytes = gate_report(&[("gate.a", "pass"), ("gate.b", "fail")], |_| {});
    assert_eq!(
        json["evidence"][0]["blake3"],
        Digest::of(&bytes).to_string().as_str()
    );
    let markdown = a.to_markdown();
    for part in [
        "Engine release checklist. Not a platform holder's certification.",
        "The package's engine commit is stated by the caller, not proven (PKG-35).",
        "unsigned",
        "- Waivers: 0\n",
        // A cell keeps its row on one line.
        "gate.b failed: fail \\| why |",
    ] {
        assert!(markdown.contains(part), "{part:?} is not in {markdown}");
    }
    // Open rows first.
    let at = |text: &str| markdown.find(text).unwrap();
    assert!(at("| T-02 ") < at("| T-01 ") && at("| T-03 ") < at("| T-01 "));
}

/// A key made for this test from a label. Test keys are never written into the repo.
fn key(kind: KeyKind, label: &str) -> SigningKey {
    SigningKey::from_seed(kind, Digest::of(label.as_bytes()).0)
}

fn notices() -> Notices {
    Notices::new("game", Vec::new(), Vec::new()).unwrap()
}

/// Packs a stand-in game and returns its image folder and archive.
fn pack_pc(dir: &Path, signer: &SigningKey, shipping: bool) -> (PathBuf, PathBuf) {
    write(&dir.join("game.exe"), b"MZ stand-in game binary");
    let request = PackRequest {
        product: "game".into(),
        version: "1.0.0".into(),
        target: PlatformTarget::pc(PcOs::Windows, Arch::X86_64, PcStore::Sideload),
        profile: "client-ship".into(),
        shipping,
        build_id: Some(BuildId(0x77)),
        executable: dir.join("game.exe"),
        runtime_dir: None,
        content_dir: None,
        pso_dir: None,
        notices: notices(),
        bundle_id: None,
        microphone_use: None,
        symbols: Default::default(),
    };
    let packed = Packager::new(&PackageSettings::default())
        .unwrap()
        .pack(
            &request,
            &dir.join("image"),
            signer,
            &CodeSignConfig::default(),
        )
        .unwrap();
    let zip = dir.join("game.zip");
    write_archive(&packed.dir, &packed.manifest, &zip).unwrap();
    (packed.dir, zip)
}

/// A static ELF64 executable's header, enough for the server image's checks.
fn elf() -> Vec<u8> {
    let mut out = vec![0u8; 64 + 56];
    out[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    out[16] = 2;
    out[18] = 62;
    out[0x20] = 64;
    out[0x36] = 56;
    out[0x38] = 1;
    out[64] = 1;
    out
}

/// Writes a server image, with `edit` applied to its input.
fn pack_server(out: &Path, edit: impl Fn(&mut ServerImageInput<'_>)) {
    let crates = [LinkedCrate {
        name: "euc_kernel".into(),
        side: "shared".into(),
    }];
    let binary = elf();
    let mut input = ServerImageInput {
        binary_name: "server",
        binary: &binary,
        notices: "NOTICES\n",
        build_id: BuildId(0x1234),
        arch: Arch::X86_64,
        health_port: 7777,
        crates: &crates,
        features: &[],
        base: None,
        accepted: &[],
        accepted_unsigned: false,
        accepted_dev: false,
    };
    edit(&mut input);
    build_server_image(&input).unwrap().write(out).unwrap();
}

/// Packs a small web release with one content package into `dir/release`.
fn pack_release(dir: &Path) -> PathBuf {
    let site = dir.join("site");
    write(
        &site.join("index.html"),
        "<html>\n<head>\n</head>\n<body><script type=\"module\">\nimport init from \
         \"./game.js\";\n</script></body>\n</html>\n",
    );
    write(
        &site.join("game.js"),
        "export default function init(p = new URL('game_bg.wasm', import.meta.url)) {}\n",
    );
    write(&site.join("game_bg.wasm"), b"\0asm\x01\0\0\0");
    write(
        &site.join("snippets/game-0123/inline0.js"),
        "export function now() { return 0; }\n",
    );
    write(&site.join("content.mpak"), mpak(1));
    let out = dir.join("release");
    pack_web(
        &WebPackRequest {
            site,
            max_wasm_mb: 1,
            wasm_opt: WasmOpt::Skip,
            notices: notices(),
        },
        &out,
    )
    .unwrap();
    out
}

fn mpak(seed: u8) -> Vec<u8> {
    let mut writer = euc_io::PackageWriter::new(seed.into(), 0);
    writer.set_block_leaves(true);
    writer
        .add(euc_io::PackageAsset {
            id: euc_asset_db::AssetId::from_path("a.bin"),
            type_name: "file".into(),
            path: Some("a.bin".into()),
            locality: 0,
            levels: vec![vec![seed; 4096]],
        })
        .unwrap();
    writer.finish().unwrap()
}

/// The page names neither the snippets nor the notices by hash, so the key has to cover them.
#[test]
fn a_changed_snippet_or_notice_is_another_web_build() {
    let temp = Temp::new("web-key");
    let release = pack_release(&temp.join("web"));
    let open = || CertBuild::open(CertPlatform::Web, &release, &[], COMMIT).unwrap();
    let snippet = release.join("snippets/game-0123/inline0.js");
    assert!(snippet.is_file());
    let first = open();
    assert_eq!(open().key, first.key);
    for file in [snippet, release.join("NOTICES.txt")] {
        let bytes = std::fs::read(&file).unwrap();
        // The compressed copies follow, as a repack would write them.
        let put = |bytes: &[u8]| {
            write(&file, bytes);
            for (ext, packed) in [
                ("br", euc_package::web::brotli(bytes)),
                ("gz", euc_package::web::gzip(bytes)),
            ] {
                let copy = PathBuf::from(format!("{}.{ext}", file.display()));
                if copy.exists() {
                    write(&copy, packed);
                }
            }
        };
        put(&[&bytes[..], b"\n// changed\n"].concat());
        let changed = open();
        assert_ne!(changed.key, first.key, "{}", file.display());
        let mut entry = sign("T-03", Decision::Done, "");
        entry.build = first.key.clone();
        refused(
            CertReport::evaluate(
                changed,
                &[Checklist {
                    platform: CertPlatform::Web,
                    ..list()
                }],
                false,
                &gates(),
                &[green()],
                &[entry],
                &BTreeMap::new(),
            ),
            &["T-03", "none carries over"],
        );
        put(&bytes);
        assert_eq!(open().key, first.key);
    }
}

#[test]
fn an_unverified_or_dev_package_gives_no_report() {
    let temp = Temp::new("packages");
    let open = |platform, package: &Path, trusted: &[PublicKey]| {
        CertBuild::open(platform, package, trusted, COMMIT)
    };

    // PC: the folder and the archive give the manifest's build id.
    let pc = |package: &Path, trusted: &[PublicKey]| open(CertPlatform::Pc, package, trusted);
    let release = key(KeyKind::Release, "cert-release");
    let trusted = [release.public_key()];
    let (image, zip) = pack_pc(&temp.join("ship"), &release, true);
    for package in [&image, &zip] {
        assert_eq!(pc(package, &trusted).unwrap().key, BuildId(0x77).to_hex());
        let stranger = key(KeyKind::Release, "cert-stranger");
        refused(pc(package, &[stranger.public_key()]), &["not trusted"]);
        refused(pc(package, &[]), &["not trusted"]);
        refused(
            CertBuild::open(CertPlatform::Pc, package, &trusted, "main"),
            &["40 hex digits"],
        );
    }
    let (rehearsal, _) = pack_pc(&temp.join("rehearsal"), &release, false);
    refused(pc(&rehearsal, &trusted), &["not a shipping one"]);
    let dev = key(KeyKind::Dev, "cert-dev");
    let (dev_image, dev_zip) = pack_pc(&temp.join("dev"), &dev, false);
    for package in [&dev_image, &dev_zip] {
        refused(pc(package, &[dev.public_key()]), &["dev key"]);
    }
    write(&image.join("extra.dll"), b"x");
    refused(pc(&image, &trusted), &["extra.dll"]);
    assert!(pc(&temp.join("nothing"), &trusted).is_err());

    // The dedicated server.
    let server = |package: &Path| open(CertPlatform::DedicatedServer, package, &[]);
    let good = temp.join("server");
    pack_server(&good, |_| {});
    assert_eq!(server(&good).unwrap().key, BuildId(0x1234).to_hex());
    let unsigned = temp.join("server-unsigned");
    pack_server(&unsigned, |input| input.accepted_unsigned = true);
    refused(server(&unsigned), &["unsigned client"]);
    let dev = temp.join("server-dev");
    pack_server(&dev, |input| input.accepted_dev = true);
    refused(server(&dev), &["dev key"]);
    let based = temp.join("server-base");
    pack_server(&based, |input| {
        input.base = euc_package::server_image::BaseImage::parse("example.org/base").unwrap()
    });
    refused(server(&based), &["base image"]);
    // The descriptor is not signed, so it is held to the image it describes.
    let descriptor = good.join(DESCRIPTOR_FILE);
    let text = std::fs::read_to_string(&descriptor).unwrap();
    for (from, to, says) in [
        ("\"tools\":false", "\"tools\":true", "tools feature"),
        ("\"editor\":false", "\"editor\":true", "editor feature"),
        ("\"test_only\":false", "\"test_only\":true", "test-only"),
        ("1234\"", "1235\"", "build-id label"),
        ("\"format\":1", "\"format\":2", "format 2"),
    ] {
        assert!(text.contains(from), "{from} is not in {text}");
        write(&descriptor, text.replacen(from, to, 1));
        refused(server(&good), &[says]);
    }
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    for field in ["digest", "oci_digest"] {
        let digest = json[field].as_str().unwrap();
        let other = format!("{}{}", &digest[..digest.len() - 64], "0".repeat(64));
        write(&descriptor, text.replacen(digest, &other, 1));
        assert!(server(&good).is_err(), "{field}");
    }
    write(&descriptor, text);
    server(&good).unwrap();
    // One changed byte in any blob: the manifest, the config or the layer.
    let blobs: Vec<PathBuf> = std::fs::read_dir(good.join("blobs/sha256"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(blobs.len(), 3);
    for blob in blobs {
        let bytes = std::fs::read(&blob).unwrap();
        let mut changed = bytes.clone();
        changed[10] ^= 1;
        write(&blob, changed);
        refused(server(&good), &["differs"]);
        write(&blob, bytes);
    }

    // The web release.
    let web = |package: &Path| open(CertPlatform::Web, package, &[]);
    let release = pack_release(&temp.join("web"));
    let page_file = release.join("index.html");
    let page = std::fs::read_to_string(&page_file).unwrap();
    assert_eq!(web(&release).unwrap().key.len(), 32);
    // The folder `xtask web` writes is not a release.
    refused(web(&temp.join("web/site")), &["content-hashed game.js"]);
    let digests = page
        .lines()
        .find(|line| line.contains("euc-content-digests"))
        .unwrap();
    let pin = &digests[digests.len() - 66..digests.len() - 2];
    for (changed, says) in [
        (page.replace(digests, ""), "does not pin"),
        (
            page.replace(digests, &format!("<!-- {digests} -->")),
            "does not pin",
        ),
        (
            page.replace(digests, &format!("{digests}{digests}")),
            "two euc-content-digests",
        ),
        (page.replace(pin, &"0".repeat(64)), "as index.html pins it"),
        (
            page.replace("name=\"euc-content\"", "name='euc-content'"),
            "in a form",
        ),
    ] {
        assert_ne!(changed, page);
        write(&page_file, changed);
        refused(web(&release), &[says]);
    }
    write(&page_file, &page);
    // A package the page does not pin, which the browser client could load by its fixed name.
    write(&release.join("content.mpak"), mpak(2));
    refused(web(&release), &["does not pin", "content.mpak"]);
    std::fs::remove_file(release.join("content.mpak")).unwrap();
    web(&release).unwrap();
    // A compressed copy, which a host serves in the file's place, that holds something else, or
    // that is of no file here.
    for ext in ["br", "gz"] {
        let copy = release.join(format!("index.html.{ext}"));
        let packed = std::fs::read(&copy).unwrap();
        let other = page.replace("euc-content", "xuc-content");
        let forged = if ext == "br" {
            euc_package::web::brotli(other.as_bytes())
        } else {
            euc_package::web::gzip(other.as_bytes())
        };
        for bytes in [&forged[..], &packed[..packed.len() / 2], b""] {
            write(&copy, bytes);
            refused(web(&release), &[&format!("index.html.{ext}")]);
        }
        write(&copy, &packed);
        web(&release).unwrap();
    }
    write(
        &release.join("content.mpak.gz"),
        euc_package::web::gzip(b"x"),
    );
    assert!(web(&release).is_err());
    std::fs::remove_file(release.join("content.mpak.gz")).unwrap();
    // One changed byte in the module, the wasm or the package.
    for ext in ["js", "wasm", "mpak"] {
        let file = std::fs::read_dir(&release)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|e| e == ext))
            .unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        write(&file, changed);
        assert!(web(&release).is_err(), "{ext}");
        write(&file, bytes);
    }
    web(&release).unwrap();
}

/// A project of its own with [`LIST`] as its web checklist and these gates.
fn project(dir: &Path) -> PathBuf {
    let project = dir.join("project");
    write(&project.join("cert/web.ron"), LIST);
    write(
        &project.join("verify/gates/all.ron"),
        r#"[(id: "gate.a", kind: Unit, timeout_s: 1), (id: "gate.b", kind: Unit, timeout_s: 1)]"#,
    );
    project
}

#[test]
fn cert_exit_codes() {
    let temp = Temp::new("exit-codes");
    let project = project(&temp);
    let release = pack_release(&temp.join("web"));
    write(
        &temp.join("report.json"),
        gate_report(&[("gate.a", "pass"), ("gate.b", "pass")], |_| {}),
    );
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_euc-package"))
            .current_dir(&*temp)
            .arg("cert")
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let here = ["--project", "project"];
    let (code, out, err) = run(&["check", here[0], here[1]]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.ends_with("cert ok: 1 checklists, 4 rows (2 Auto, 2 Manual)\n"),
        "{out}"
    );

    let base = [
        "report",
        "--platform",
        "web",
        "--package",
        "web/release",
        "--commit",
        COMMIT,
        "--gates",
        "report.json",
        "--out",
        "out",
        here[0],
        here[1],
    ];
    let (code, out, err) = run(&base);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("certification incomplete: 2 open items"),
        "{err}"
    );
    let last = out.lines().last().unwrap();
    assert!(
        last.starts_with("cert: blocked: 0 fail, 2 pending, 0 waived, 2 pass (build "),
        "{out}"
    );
    for name in [CERT_REPORT_JSON, CERT_REPORT_MARKDOWN] {
        assert!(temp.join("out").join(name).is_file(), "{name}");
    }

    // Signed off by the test's own person, for this build.
    let key = CertBuild::open(CertPlatform::Web, &release, &[], COMMIT)
        .unwrap()
        .key;
    let entry = |item: &str| {
        format!(
            "(item: \"{item}\", build: \"{key}\", by: \"Ada\", date: \"2027-01-31\", decision: Done),"
        )
    };
    write(
        &temp.join("signoffs.ron"),
        format!("[{}{}]", entry("T-03"), entry("T-04")),
    );
    let signed: Vec<&str> = base
        .iter()
        .copied()
        .chain(["--signoffs", "signoffs.ron"])
        .collect();
    let (code, out, err) = run(&signed);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.ends_with(&format!(
            "cert: ready: 0 fail, 0 pending, 0 waived, 2 pass, 2 signed off (build {key})\n"
        )),
        "{out}"
    );

    // Refused: evidence of another commit, and an outside checklist's report in the project.
    std::fs::remove_dir_all(temp.join("out")).unwrap();
    let other = "f".repeat(40);
    let moved: Vec<&str> = base
        .iter()
        .map(|a| if *a == COMMIT { &other } else { *a })
        .collect();
    assert_eq!(run(&moved).0, 1);
    write(
        &temp.join("more.ron"),
        r#"(platform: Web, items: [(id: "X-1", owner: "me", kind: Manual, text: "More.", clause: "EXAMPLE-1")])"#,
    );
    let inside: Vec<&str> = base
        .iter()
        .map(|a| if *a == "out" { "project/out" } else { *a })
        .chain(["--checklist", "more.ron"])
        .collect();
    let (code, _, err) = run(&inside);
    assert_eq!(code, 1);
    assert!(err.contains("outside"), "{err}");
    assert!(!temp.join("out").exists() && !project.join("out").exists());
    write(&project.join("cert/bad.ron"), "(platform: Web, items: [])");
    assert_eq!(run(&["check", here[0], here[1]]).0, 1);
    // A good checklist under a name no report reads.
    write(&project.join("cert/bad.ron"), LIST.replace("T-", "U-"));
    let (code, _, err) = run(&["check", here[0], here[1]]);
    assert_eq!(code, 1);
    assert!(
        err.contains("bad.ron") && err.contains("a report reads web.ron"),
        "{err}"
    );

    // Usage: no command, an unknown one, a missing option, an unknown option or platform, a
    // trusted key where nothing is signed, and none where something is.
    let without_gates: Vec<&str> = base
        .iter()
        .copied()
        .filter(|a| !["--gates", "report.json"].contains(a))
        .collect();
    let pc: Vec<&str> = base
        .iter()
        .map(|a| if *a == "web" { "pc" } else { *a })
        .collect();
    let console: Vec<&str> = base
        .iter()
        .map(|a| if *a == "web" { "elsewhere" } else { *a })
        .collect();
    let trusting: Vec<&str> = base.iter().copied().chain(["--trust", "k.pub"]).collect();
    for args in [
        &[][..],
        &["approve"],
        &["check", "--upload"],
        &["check", "--checklist"],
        &["report", "extra"],
        &without_gates,
        &pc,
        &console,
        &trusting,
    ] {
        let (code, _, err) = run(args);
        assert_eq!(code, 2, "{args:?}: {err}");
    }
}

/// Every Auto row's evidence names tests that exist, so a renamed test cannot leave a row
/// claiming a check nobody runs.
#[test]
fn the_unit_test_evidence_names_real_tests() {
    let crates = repository().join("engine/crates");
    let source = |krate: &str, file: &str| {
        let group = std::fs::read_dir(&crates)
            .unwrap()
            .map(|entry| entry.unwrap().path().join(krate))
            .find(|dir| dir.is_dir())
            .unwrap_or_else(|| panic!("no crate {krate}"));
        std::fs::read_to_string(group.join(file)).unwrap()
    };
    let mut named = 0;
    for item in committed().into_iter().flat_map(|list| list.items) {
        if item.kind
            != (CertKind::Auto {
                gate: "gate.unit".into(),
            })
        {
            continue;
        }
        let (mut krate, mut text) = (String::new(), String::new());
        for word in item.evidence.unwrap().split_whitespace() {
            let word = word.trim_end_matches([';', ',', ':']);
            if word.starts_with("euc_") {
                krate = word.into();
            } else if word.ends_with(".rs") {
                text = source(&krate, word);
            } else if word.contains('_') {
                assert!(
                    text.contains(&format!("#[test]\nfn {word}()"))
                        || text.contains(&format!("#[test]\n    fn {word}()")),
                    "{}: no test {word} in {krate}",
                    item.id
                );
                named += 1;
            }
        }
    }
    assert!(named >= 15, "{named}");
}
