//! Crash reports before the player chooses (TELE-14): ingest stores a minimal crash declared
//! `unasked` only from a named region whose signed policy entry turns the switch on, the client
//! sends one only when the signed config lists the account's residency region, nothing else is
//! on the wire at `unasked`, and choosing Nothing removes what is queued, now and after a
//! restart. Rules: reviews/tele14-expansion-review.md.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_reflect::settings::SettingValue;
use euc_telemetry::*;

const GAME: &str = "test-game";
const SEED: [u8; 32] = [5u8; 32];

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-tele14-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn registry() -> Arc<EventRegistry> {
    Arc::new(EventRegistry::engine().unwrap())
}

fn entry(region: &str, switch: bool) -> RegionPolicy {
    RegionPolicy {
        region: region.into(),
        crash_retention_days: 3,
        event_retention_days: 1,
        approved_by: "test fixture".into(),
        approved_on: "2026-11-05".into(),
        document: "test fixture".into(),
        crashes_without_consent: switch,
    }
}

/// An ingest serving `test-a` (home, the switch on) and `test-b` (the switch off).
fn ingest() -> IngestServer {
    let policies =
        RegionPolicies::new(GAME, vec![entry("test-a", true), entry("test-b", false)]).unwrap();
    let config = IngestConfig::new(
        registry(),
        SymbolIndex::new(),
        policies,
        GAME,
        &["test-a", "test-b"],
        "test-a",
    );
    IngestServer::start_with(config).unwrap()
}

fn minimal() -> CrashUpload {
    CrashUpload {
        build_id: BuildId(0xb1).to_string(),
        session: None,
        gpu: "Test GPU".into(),
        message: String::new(),
        frames: vec!["main".into()],
        recent_spans: vec!["euc.frame".into()],
        modules: Vec::new(),
    }
}

fn body(upload: &CrashUpload) -> Vec<u8> {
    serde_json::to_vec(upload).unwrap()
}

fn post(server: &IngestServer, path: &str, body: Vec<u8>, headers: &[(&str, &str)]) -> u16 {
    let content_type = if path == EVENTS_PATH {
        BATCH_CONTENT_TYPE
    } else {
        "application/json"
    };
    let mut r = Request::post(path, content_type, body);
    for (k, v) in headers {
        r = r.with_header(k, v);
    }
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    t.send(&r).unwrap().status
}

/// A signed config document listing `regions`, with the upload switch when `upload` is given.
fn signed(regions: &[&str], generation: u64, upload: Option<bool>, seed: &[u8; 32]) -> Vec<u8> {
    let doc = RemoteConfig {
        generation,
        entries: upload
            .map(|on| ConfigEntry {
                cvar: UPLOAD_KEY.into(),
                value: SettingValue::Bool(on),
                rollout_percent: 100,
                region: None,
                build_min: None,
                builds: Vec::new(),
            })
            .into_iter()
            .collect(),
        crashes_without_consent: regions.iter().map(|r| r.to_string()).collect(),
    };
    SignedConfig::sign(&doc, seed).unwrap().to_bytes().unwrap()
}

/// Each request: path, declared consent and region.
type Log = Arc<Mutex<Vec<(String, Option<String>, Option<String>)>>>;

/// Forwards to the loopback ingest and logs each request. With `withdraw` set, the first crash
/// upload lowers that sink's consent to `none`, as another thread would, and fails.
struct Recorder {
    inner: HttpTransport,
    log: Log,
    withdraw: Arc<Mutex<Option<Arc<BatchingSink>>>>,
    fail_crashes: bool,
}

impl Transport for Recorder {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        self.log.lock().unwrap().push((
            request.path.clone(),
            header(CONSENT_HEADER),
            header(REGION_HEADER),
        ));
        if request.path == CRASH_PATH {
            if let Some(sink) = self.withdraw.lock().unwrap().take() {
                sink.set_consent(Consent::None);
                return Err(TelemetryError::Transport("cut".into()));
            }
            if self.fail_crashes {
                return Err(TelemetryError::Transport("offline".into()));
            }
        }
        self.inner.send(request)
    }
}

struct Rig {
    client: TelemetryClient,
    log: Log,
    withdraw: Arc<Mutex<Option<Arc<BatchingSink>>>>,
}

fn settings(consent: Consent, upload: bool) -> TelemetrySettings {
    TelemetrySettings {
        consent,
        upload,
        ..TelemetrySettings::default()
    }
}

/// A client at `consent` with a recording transport, a config cache trusting [`SEED`] and the
/// residency region `region` (empty for none, as before login).
fn rig(
    server: &IngestServer,
    consent: Consent,
    upload: bool,
    region: &str,
    spool: Option<Spool>,
    fail_crashes: bool,
) -> Rig {
    let mut client = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings(consent, upload),
        BuildId(0xb1),
        SessionId(9),
    );
    let log: Log = Arc::default();
    let withdraw = Arc::new(Mutex::new(None));
    let transport = Recorder {
        inner: HttpTransport::loopback(server.addr()).unwrap(),
        log: log.clone(),
        withdraw: withdraw.clone(),
        fail_crashes,
    };
    client.set_uploader(Uploader::new(Box::new(transport), spool));
    client.set_config_cache(ConfigCache::new(public_key(&SEED), None));
    let account = (!region.is_empty()).then_some(TelemetryAccount(7));
    client.set_account(account, region).unwrap();
    Rig {
        client,
        log,
        withdraw,
    }
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
}

/// Writes one report with diagnostics' own writer: a free-text message, a session and frames.
fn write_report(dir: &Path, frames: &[&str]) {
    let mut report = euc_diagnostics::CrashReport::new(
        euc_diagnostics::CrashKind::Panic,
        "could not open C:\\Users\\sam\\save.dat",
        frames.iter().map(|f| f.to_string()).collect(),
    );
    report.build_id = BuildId(0xb1).to_string();
    report.session = "3".into();
    report.write(&dir.join("3")).unwrap();
}

fn crash_dir(name: &str) -> PathBuf {
    let dir = temp(name);
    write_report(&dir, &["main", "game::tick"]);
    dir
}

fn requests(log: &Log) -> Vec<(String, Option<String>, Option<String>)> {
    log.lock().unwrap().clone()
}

#[test]
fn an_unasked_crash_is_stored_only_where_the_region_allows_it() {
    let server = ingest();
    let unasked = [(CONSENT_HEADER, "unasked"), (REGION_HEADER, "test-a")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &unasked), 200);
    let off = [(CONSENT_HEADER, "unasked"), (REGION_HEADER, "test-b")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &off), 403);
    // No region header: the home region by default, which never qualifies.
    let defaulted = [(CONSENT_HEADER, "unasked")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &defaulted), 403);

    let store = server.store();
    let a = store.region("test-a");
    assert_eq!(a.crashes.len(), 1);
    assert!(a.crashes[0].unasked, "marked, so erasure can find it");
    assert!(!a.crashes[0].defaulted);
    assert_eq!(a.unasked_crashes, 1);
    assert!(store.region("test-b").crashes.is_empty());
    assert_eq!(store.refused_crashes, 2);

    // A crash under consent is stored as before, and not marked.
    let crashes = [(CONSENT_HEADER, "crashes"), (REGION_HEADER, "test-b")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &crashes), 200);
    let b = server.store().region("test-b");
    assert!(!b.crashes[0].unasked);
    assert_eq!(b.unasked_crashes, 0);
}

#[test]
fn a_crash_declared_none_is_refused_even_where_the_region_allows_unasked() {
    let server = ingest();
    let none = [(CONSENT_HEADER, "none"), (REGION_HEADER, "test-a")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &none), 403);
    let missing = [(REGION_HEADER, "test-a")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &missing), 403);
    assert!(server.store().crashes().is_empty());
    assert_eq!(server.store().refused_crashes, 2);
}

#[test]
fn a_tele10_ingest_refuses_unasked_with_403() {
    // An ingest from before TELE-14 does not know `unasked`; it reads an unknown value as
    // `none`, which this ingest still does for any value it does not know.
    assert_eq!(Consent::parse("unasked-v2"), Consent::None);
    let server = ingest();
    let unknown = [(CONSENT_HEADER, "unasked-v2"), (REGION_HEADER, "test-a")];
    assert_eq!(post(&server, CRASH_PATH, body(&minimal()), &unknown), 403);
    assert!(server.store().crashes().is_empty());
}

#[test]
fn unasked_allows_no_events() {
    let server = ingest();
    let batch = br#"{"events":[
        {"name":"crash","time_s":0,"session":1,"build":"1","props":{"top_frame":"main","frames":1}},
        {"name":"perf.hitch","time_s":0,"session":1,"build":"1","props":{"frame_ms":40.0,"budget_ms":16.0,"cell":0}},
        {"name":"session.start","time_s":0,"session":1,"build":"1","props":{"mode":"mission"}}
    ]}"#
    .to_vec();
    let unasked = [(CONSENT_HEADER, "unasked"), (REGION_HEADER, "test-a")];
    assert_eq!(post(&server, EVENTS_PATH, batch, &unasked), 200);
    let store = server.store();
    assert!(store.events().is_empty());
    assert_eq!(store.refused_consent, 3);
}

#[test]
fn a_policy_document_without_the_switch_reads_as_off() {
    let signed =
        r#"approved_by: "test fixture", approved_on: "2026-11-05", document: "test fixture""#;
    let doc = |switch: &str| {
        format!(
            "(game: {GAME:?}, regions: [(region: \"eu\", crash_retention_days: 1, \
             event_retention_days: 1, {signed}{switch})])"
        )
    };
    let off = RegionPolicies::from_ron(&doc("")).unwrap();
    assert!(!off.get("eu").unwrap().crashes_without_consent);
    let on = RegionPolicies::from_ron(&doc(", crashes_without_consent: true")).unwrap();
    assert!(on.get("eu").unwrap().crashes_without_consent);
}

#[test]
fn an_unasked_crash_is_minimal() {
    let dir = temp("minimal");
    write_report(&dir, &["main", "player@example.com", "game::tick"]);
    let (_, report) = find_reports(&dir).unwrap().remove(0);
    let upload = CrashUpload::minimal(&report, "Test GPU", &["euc.frame", "10.0.0.1"]);
    assert_eq!(upload.message, "", "the panic note is free text");
    assert_eq!(upload.session, None, "a session joins to its events");
    assert_eq!(upload.frames, ["main", "game::tick"]);
    assert_eq!(upload.recent_spans, ["euc.frame"]);
    assert_eq!(upload.build_id, BuildId(0xb1).to_string());
    assert_eq!(upload.gpu, "Test GPU");
    assert!(upload.is_minimal());

    // Ingest refuses an `unasked` crash that is not minimal, and stores nothing.
    let server = ingest();
    let unasked = [(CONSENT_HEADER, "unasked"), (REGION_HEADER, "test-a")];
    let with = |change: fn(&mut CrashUpload)| {
        let mut u = minimal();
        change(&mut u);
        body(&u)
    };
    for bad in [
        with(|u| u.message = "stopped".into()),
        with(|u| u.session = Some(3)),
        with(|u| u.frames.push("player@example.com".into())),
        with(|u| u.recent_spans.push("2001:db8::1".into())),
    ] {
        assert_eq!(post(&server, CRASH_PATH, bad, &unasked), 400);
    }
    assert!(server.store().crashes().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unasked_client_sends_crashes_only_with_a_signed_region_list() {
    // Allowed: the signed list names the account's region.
    let server = ingest();
    let dir = crash_dir("allowed");
    let mut r = rig(&server, Consent::Unasked, true, "test-a", None, false);
    assert!(r.client.consent_prompt_needed());
    // Before the config is known nothing goes, and the report stays.
    assert_eq!(
        r.client
            .upload_crash_reports(&dir, "Test GPU", &["euc.frame"]),
        Err(TelemetryError::NoConsent)
    );
    assert!(requests(&r.log).is_empty());
    server.set_config(signed(&["test-a"], 1, None, &SEED));
    assert!(r.client.tick(0.0, ok).config.unwrap().is_ok());
    assert!(r.client.unasked_crash_allowed());
    let sent = r
        .client
        .upload_crash_reports(&dir, "Test GPU", &["euc.frame"])
        .unwrap();
    assert_eq!(sent.len(), 1);
    assert!(find_reports(&dir).unwrap().is_empty(), "sent, so removed");
    let stored = server.store().region("test-a");
    assert_eq!(stored.unasked_crashes, 1);
    let upload = &stored.crashes[0].crash.upload;
    assert_eq!(
        (upload.message.as_str(), upload.session),
        ("", None),
        "only the minimal form"
    );
    assert_eq!(
        requests(&r.log),
        [
            (CONFIG_PATH.to_string(), None, None),
            (
                CRASH_PATH.to_string(),
                Some("unasked".to_string()),
                Some("test-a".to_string())
            ),
        ]
    );
    let _ = std::fs::remove_dir_all(dir);

    // Refused: a bad signature, a list without the region, upload off, the kill switch.
    let other_seed = [6u8; 32];
    let cases: [(&str, Vec<u8>, bool); 4] = [
        (
            "bad-signature",
            signed(&["test-a"], 1, None, &other_seed),
            true,
        ),
        ("not-listed", signed(&["test-b"], 1, None, &SEED), true),
        ("upload-off", signed(&["test-a"], 1, None, &SEED), false),
        (
            "kill-switch",
            signed(&["test-a"], 1, Some(false), &SEED),
            true,
        ),
    ];
    for (name, document, upload) in cases {
        let server = ingest();
        let dir = crash_dir(name);
        let mut r = rig(&server, Consent::Unasked, upload, "test-a", None, false);
        server.set_config(document);
        let _ = r.client.upload_crash_reports(&dir, "Test GPU", &[]);
        let _ = r.client.tick(0.0, ok);
        assert!(!r.client.unasked_crash_allowed(), "{name}");
        assert!(
            r.client
                .upload_crash_reports(&dir, "Test GPU", &[])
                .is_err(),
            "{name}"
        );
        assert!(
            requests(&r.log).iter().all(|(p, _, _)| p != CRASH_PATH),
            "{name}: no crash upload"
        );
        assert!(server.store().crashes().is_empty(), "{name}");
        assert_eq!(find_reports(&dir).unwrap().len(), 1, "{name}: report kept");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn unasked_without_the_switch_puts_nothing_on_the_wire() {
    let server = ingest();
    server.set_config(signed(&["test-a"], 1, None, &SEED));
    // Unasked, a region, no crash waiting: nothing is sent, not even a config fetch.
    let mut r = rig(&server, Consent::Unasked, true, "test-a", None, false);
    assert!(!r
        .client
        .emit(
            "session.start",
            0.0,
            &[("mode", Prop::Str("mission".into()))]
        )
        .unwrap());
    r.client.frame(0.0, 50.0, 16.0, 0);
    for t in 0..5 {
        let report = r.client.tick(f64::from(t) * 100.0, ok);
        assert!(report.config.is_none() && report.upload.is_none());
    }
    let dir = temp("empty");
    assert_eq!(
        r.client.upload_crash_reports(&dir, "Test GPU", &[]),
        Ok(Vec::new()),
        "no report: nothing to wait for"
    );
    let _ = r.client.tick(600.0, ok);
    assert!(requests(&r.log).is_empty());

    // Nothing, ever: `none` with a report waiting and the region listed.
    let dir = crash_dir("none");
    let mut r = rig(&server, Consent::None, true, "test-a", None, false);
    assert!(!r.client.consent_prompt_needed());
    assert_eq!(
        r.client.upload_crash_reports(&dir, "Test GPU", &[]),
        Err(TelemetryError::NoConsent)
    );
    for t in 0..5 {
        let _ = r.client.tick(f64::from(t) * 100.0, ok);
    }
    assert!(requests(&r.log).is_empty());
    assert_eq!(server.store().requests, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn before_login_an_unasked_client_sends_nothing() {
    let server = ingest();
    server.set_config(signed(&["test-a"], 1, None, &SEED));
    let dir = crash_dir("login");
    let mut r = rig(&server, Consent::Unasked, true, "", None, false);
    assert_eq!(
        r.client.upload_crash_reports(&dir, "Test GPU", &[]),
        Err(TelemetryError::NoConsent)
    );
    for t in 0..5 {
        let _ = r.client.tick(f64::from(t) * 100.0, ok);
    }
    assert!(
        requests(&r.log).is_empty(),
        "no region: not even a config fetch"
    );
    assert_eq!(
        find_reports(&dir).unwrap().len(),
        1,
        "the report stays local"
    );

    // Once the account's region is known, the next tick learns the list and the crash goes.
    r.client
        .set_account(Some(TelemetryAccount(7)), "test-a")
        .unwrap();
    assert!(r
        .client
        .upload_crash_reports(&dir, "Test GPU", &[])
        .is_err());
    let _ = r.client.tick(1000.0, ok);
    assert_eq!(
        r.client
            .upload_crash_reports(&dir, "Test GPU", &[])
            .unwrap()
            .len(),
        1
    );
    assert_eq!(server.store().region("test-a").unasked_crashes, 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn objection_purges_unasked_crashes_and_in_flight_failures() {
    // A crash in flight when the player objects is not spooled.
    let server = ingest();
    server.set_config(signed(&["test-a"], 1, None, &SEED));
    let dir = crash_dir("in-flight");
    let spool_dir = temp("in-flight-spool");
    let spool = Spool::open(&spool_dir, 8).unwrap();
    let mut r = rig(
        &server,
        Consent::Unasked,
        true,
        "test-a",
        Some(spool.clone()),
        false,
    );
    let _ = r.client.upload_crash_reports(&dir, "Test GPU", &[]);
    let _ = r.client.tick(0.0, ok);
    *r.withdraw.lock().unwrap() = Some(r.client.sink().clone());
    assert_eq!(
        r.client.upload_crash_reports(&dir, "Test GPU", &[]),
        Err(TelemetryError::NoConsent)
    );
    assert!(
        spool.pending().is_empty(),
        "consent read again: nothing kept"
    );
    assert!(server.store().crashes().is_empty());

    // A crash spooled while unasked is removed as soon as the player objects.
    let dir2 = crash_dir("spooled");
    let mut r = rig(
        &server,
        Consent::Unasked,
        true,
        "test-a",
        Some(spool.clone()),
        true,
    );
    let _ = r.client.upload_crash_reports(&dir2, "Test GPU", &[]);
    let _ = r.client.tick(0.0, ok);
    assert!(matches!(
        r.client.upload_crash_reports(&dir2, "Test GPU", &[]),
        Ok(v) if v.is_empty()
    ));
    assert_eq!(
        spool.pending().iter().map(|(_, k)| *k).collect::<Vec<_>>(),
        [SpoolKind::UnaskedCrash]
    );
    r.client.apply_settings(settings(Consent::None, true));
    assert!(
        spool.pending().is_empty(),
        "removed by the objection itself"
    );
    assert!(server.store().crashes().is_empty());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
    let _ = std::fs::remove_dir_all(spool_dir);
}

#[test]
fn choosing_nothing_deletes_unasked_crash_files_and_sends_nothing_after() {
    let server = ingest();
    server.set_config(signed(&["test-a"], 1, None, &SEED));
    let spool_dir = temp("restart-spool");
    let spool = Spool::open(&spool_dir, 8).unwrap();
    spool
        .push_in(SpoolKind::UnaskedCrash, Some("test-a"), &body(&minimal()))
        .unwrap();
    // The game restarts with the player's choice of Nothing saved: attaching the spool removes
    // the file before anything could be sent.
    let mut r = rig(
        &server,
        Consent::None,
        true,
        "test-a",
        Some(spool.clone()),
        false,
    );
    assert!(spool.pending().is_empty());
    for t in 0..3 {
        let _ = r.client.tick(f64::from(t) * 100.0, ok);
    }
    assert!(requests(&r.log).is_empty());
    assert!(server.store().crashes().is_empty());
    let _ = std::fs::remove_dir_all(spool_dir);
}

#[test]
fn a_spooled_unasked_crash_goes_with_the_consent_chosen_later() {
    let server = ingest();
    let spool_dir = temp("later-spool");
    let spool = Spool::open(&spool_dir, 8).unwrap();
    spool
        .push_in(SpoolKind::UnaskedCrash, Some("test-b"), &body(&minimal()))
        .unwrap();
    // Unasked, with no signed list: it waits, and nothing is sent.
    let mut r = rig(
        &server,
        Consent::Unasked,
        true,
        "test-b",
        Some(spool.clone()),
        false,
    );
    let _ = r.client.tick(0.0, ok);
    assert_eq!(spool.pending().len(), 1);
    assert!(requests(&r.log).iter().all(|(p, _, _)| p != CRASH_PATH));
    // The player chooses crash reports: it is kept, and sent under that consent.
    r.client.apply_settings(settings(Consent::Crashes, true));
    assert_eq!(spool.pending().len(), 1);
    let report = r.client.tick(100.0, ok).upload.unwrap();
    assert_eq!(report.spool_sent, 1);
    let b = server.store().region("test-b");
    assert_eq!(b.crashes.len(), 1);
    assert!(!b.crashes[0].unasked);
    assert!(requests(&r.log)
        .iter()
        .any(|(p, c, _)| p == CRASH_PATH && c.as_deref() == Some("crashes")));
    let _ = std::fs::remove_dir_all(spool_dir);
}

#[test]
fn a_spooled_unasked_crash_goes_only_to_a_listed_region() {
    // Spooled under test-a while test-a was listed (#310 review, F1).
    let server = ingest();
    let spool_dir = temp("listed-spool");
    let spool = Spool::open(&spool_dir, 8).unwrap();
    spool
        .push_in(SpoolKind::UnaskedCrash, Some("test-a"), &body(&minimal()))
        .unwrap();
    // The next run's account is in test-b, and the signed list names only test-b.
    server.set_config(signed(&["test-b"], 1, None, &SEED));
    let mut r = rig(
        &server,
        Consent::Unasked,
        true,
        "test-b",
        Some(spool.clone()),
        false,
    );
    for t in 0..3 {
        let _ = r.client.tick(f64::from(t) * 100.0, ok);
    }
    assert!(requests(&r.log).iter().any(|(p, _, _)| p == CONFIG_PATH));
    assert!(
        requests(&r.log).iter().all(|(p, _, _)| p != CRASH_PATH),
        "no crash upload to an unlisted region"
    );
    assert!(server.store().region("test-a").crashes.is_empty());
    assert_eq!(spool.pending().len(), 1, "still pending");

    // Once the list names test-a again, it goes under its own region.
    server.set_config(signed(&["test-a", "test-b"], 2, None, &SEED));
    for t in 3..6 {
        let _ = r.client.tick(f64::from(t) * 100.0, ok);
    }
    assert!(spool.pending().is_empty());
    let a = server.store().region("test-a");
    assert_eq!((a.crashes.len(), a.unasked_crashes), (1, 1));
    assert!(requests(&r.log).iter().any(|(p, c, region)| p == CRASH_PATH
        && c.as_deref() == Some("unasked")
        && region.as_deref() == Some("test-a")));
    let _ = std::fs::remove_dir_all(spool_dir);
}

#[test]
fn a_document_with_an_invalid_region_in_the_list_is_refused() {
    let bytes = signed(&["test-a", "EU West"], 1, None, &SEED);
    assert!(matches!(
        SignedConfig::verify(&bytes, &public_key(&SEED)),
        Err(TelemetryError::Config(_))
    ));
    let mut cache = ConfigCache::new(public_key(&SEED), None);
    assert!(cache.accept(&bytes, ok).is_err());
    assert!(cache.current().is_none());
    assert!(!cache.crashes_without_consent("test-a"));
    // A good one, and no region never matches.
    cache
        .accept(&signed(&["test-a"], 2, None, &SEED), ok)
        .unwrap();
    assert!(cache.crashes_without_consent("test-a"));
    assert!(!cache.crashes_without_consent("test-b"));
    assert!(!cache.crashes_without_consent(""));
}

#[test]
fn garbled_consent_reads_as_an_objection() {
    let read = |v: &str| {
        TelemetrySettings::from_settings(|k| {
            (k == CONSENT_KEY).then(|| SettingValue::Text(v.into()))
        })
        .consent
    };
    assert_eq!(read("unasked"), Consent::Unasked);
    for garbled in ["Unasked", "unasked ", "", "maybe"] {
        assert_eq!(read(garbled), Consent::None, "{garbled:?}");
    }
    // `Unasked` allows no event class and no ordinary crash report.
    assert!(Consent::Unasked.allows_nothing());
    assert!(!Consent::Unasked.allows_crashes());
    assert!(Consent::Unasked.allows_unasked_crash());
    assert!(!Consent::None.allows_unasked_crash());
    assert!(!Consent::None.keeps_unasked_crashes());
    assert!(Consent::Crashes.keeps_unasked_crashes());
    assert!(Consent::Full.keeps_unasked_crashes());
}

#[test]
fn an_unasked_spool_file_always_names_a_region() {
    let dir = temp("names");
    let spool = Spool::open(&dir, 8).unwrap();
    assert!(matches!(
        spool.push_in(SpoolKind::UnaskedCrash, None, b"{}"),
        Err(TelemetryError::BadRegion(_))
    ));
    let path = spool
        .push_in(SpoolKind::UnaskedCrash, Some("test-a"), b"{}")
        .unwrap();
    assert!(path.to_str().unwrap().ends_with("-test-a-unasked.json"));
    assert_eq!(Spool::region_of(&path).as_deref(), Some("test-a"));
    // One without a region (never written by this client) is removed, never sent.
    std::fs::write(dir.join(format!("{:020}-unasked.json", 9)), b"{}").unwrap();
    assert_eq!(spool.pending().len(), 1);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(dir);
}
