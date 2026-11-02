//! Consent and region checks at ingest (TELE-10): events beyond the declared consent are dropped,
//! each region's data is kept apart, an unserved region is refused, crash uploads need crash
//! consent unless the region's policy says otherwise, spooled files keep their region and each
//! region's retention is applied.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_telemetry::*;

const DAY: u64 = 86_400;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-tele10-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn registry() -> Arc<EventRegistry> {
    Arc::new(EventRegistry::engine().unwrap())
}

fn policy(region: &str, crashes_without_consent: bool) -> RegionPolicy {
    RegionPolicy {
        region: region.into(),
        crashes_without_consent,
        crash_retention_days: 3,
        event_retention_days: 1,
        approved_by: if crashes_without_consent {
            "Test Approver".into()
        } else {
            String::new()
        },
        approved_on: String::new(),
    }
}

/// An ingest serving `test-a` (home) and `test-b`, with a clock the test moves.
fn ingest(b_keeps_crashes: bool) -> (IngestServer, Arc<AtomicU64>) {
    let now = Arc::new(AtomicU64::new(1_000 * DAY));
    let clock = now.clone();
    let policies = RegionPolicies::new(vec![
        policy("test-a", false),
        policy("test-b", b_keeps_crashes),
    ])
    .unwrap();
    let config = IngestConfig::new(registry(), SymbolIndex::new(), policies, "test-a")
        .with_clock(Arc::new(move || clock.load(Ordering::Relaxed)));
    (IngestServer::start_with(config).unwrap(), now)
}

/// One batch with a crash, a perf and a session event.
fn mixed_batch() -> Vec<u8> {
    br#"{"events":[
        {"name":"crash","time_s":0,"session":1,"build":"1","props":{"top_frame":"main","frames":1}},
        {"name":"perf.hitch","time_s":0,"session":1,"build":"1","props":{"frame_ms":40.0,"budget_ms":16.0,"cell":0}},
        {"name":"session.start","time_s":0,"session":1,"build":"1","props":{"mode":"mission"}}
    ]}"#
    .to_vec()
}

fn post(t: &mut HttpTransport, path: &str, body: Vec<u8>, headers: &[(&str, &str)]) -> Response {
    let content_type = if path == EVENTS_PATH {
        BATCH_CONTENT_TYPE
    } else {
        "application/json"
    };
    let mut r = Request::post(path, content_type, body);
    for (k, v) in headers {
        r = r.with_header(k, v);
    }
    t.send(&r).unwrap()
}

fn crash_upload(session: u64) -> Vec<u8> {
    serde_json::to_vec(&CrashUpload {
        build_id: BuildId(0xb1).to_string(),
        session: Some(session),
        gpu: "Test GPU".into(),
        message: "stopped".into(),
        frames: vec!["main".into()],
        recent_spans: Vec::new(),
    })
    .unwrap()
}

/// Each request's headers, in order.
type HeaderLog = Arc<Mutex<Vec<Vec<(String, String)>>>>;

/// Forwards to the loopback ingest and logs each request's headers.
struct Recorder {
    inner: HttpTransport,
    log: HeaderLog,
}

impl Transport for Recorder {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        self.log.lock().unwrap().push(request.headers.clone());
        self.inner.send(request)
    }
}

fn client(server: &IngestServer, consent: Consent, spool: Option<Spool>) -> TelemetryClient {
    let mut c = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings {
            consent,
            upload: true,
            ..TelemetrySettings::default()
        },
        BuildId(0xb1),
        SessionId(1),
    );
    let transport = HttpTransport::loopback(server.addr()).unwrap();
    c.set_uploader(Uploader::new(Box::new(transport), spool));
    c
}

fn start(c: &TelemetryClient, t: f64) {
    assert!(c
        .emit("session.start", t, &[("mode", Prop::Str("mission".into()))])
        .unwrap());
}

fn names(store: &RegionStore, registry: &EventRegistry) -> Vec<String> {
    store
        .events
        .iter()
        .map(|e| registry.schema(e.event.name).unwrap().name.clone())
        .collect()
}

#[test]
fn ingest_drops_events_beyond_the_declared_consent() {
    let (server, _) = ingest(false);
    let reg = registry();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    // Crash consent keeps the crash event and drops the perf and session events.
    let r = post(
        &mut t,
        EVENTS_PATH,
        mixed_batch(),
        &[(CONSENT_HEADER, "crashes")],
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        String::from_utf8(r.body).unwrap(),
        r#"{"accepted":1,"rejected":0,"refused":2}"#
    );
    let store = server.store();
    assert_eq!(names(&store.region("test-a"), &reg), ["crash"]);
    assert_eq!(store.refused_consent, 2);
    // No consent header, `none` and an unknown level each keep nothing, and still answer 200 so
    // a client does not resend.
    for headers in [
        &[][..],
        &[(CONSENT_HEADER, "none")][..],
        &[(CONSENT_HEADER, "everything")][..],
    ] {
        assert_eq!(
            post(&mut t, EVENTS_PATH, mixed_batch(), headers).status,
            200
        );
    }
    let store = server.store();
    assert_eq!(store.events().len(), 1);
    assert_eq!(store.refused_consent, 2 + 9);
    // Full keeps all three.
    post(
        &mut t,
        EVENTS_PATH,
        mixed_batch(),
        &[(CONSENT_HEADER, "full")],
    );
    assert_eq!(server.store().region("test-a").events.len(), 4);
}

#[test]
fn ingest_routes_by_region_and_refuses_unserved_regions() {
    let (server, _) = ingest(false);
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let full = (CONSENT_HEADER, "full");
    post(
        &mut t,
        EVENTS_PATH,
        mixed_batch(),
        &[full, (REGION_HEADER, "test-b")],
    );
    post(
        &mut t,
        EVENTS_PATH,
        mixed_batch(),
        &[full, (REGION_HEADER, "test-a")],
    );
    post(&mut t, EVENTS_PATH, mixed_batch(), &[full]);
    let store = server.store();
    assert_eq!(store.region("test-b").events.len(), 3);
    assert_eq!(
        store.region("test-a").events.len(),
        6,
        "no region is the home region"
    );
    // A region not served, or not a region id, is 421 and nothing is stored.
    for region in ["test-c", "TEST-A", "../a"] {
        let r = post(
            &mut t,
            EVENTS_PATH,
            mixed_batch(),
            &[full, (REGION_HEADER, region)],
        );
        assert_eq!(r.status, 421, "{region}");
        let r = post(
            &mut t,
            CRASH_PATH,
            crash_upload(1),
            &[full, (REGION_HEADER, region)],
        );
        assert_eq!(r.status, 421, "{region}");
    }
    let store = server.store();
    assert_eq!(store.events().len(), 9);
    assert!(store.crashes().is_empty());
    assert_eq!(store.misdirected, 6);
    assert_eq!(
        store.regions.keys().collect::<Vec<_>>(),
        ["test-a", "test-b"]
    );

    // A client whose region is not served spools its batch and keeps it.
    let dir = temp("misdirected");
    let mut c = client(&server, Consent::Full, Some(Spool::open(&dir, 8).unwrap()));
    c.set_account(None, "test-c");
    start(&c, 0.0);
    let report = c.tick(100.0, |_, _| Ok(())).upload.unwrap();
    assert_eq!((report.batches_sent, report.spooled), (0, 1));
    let pending = Spool::open(&dir, 8).unwrap().pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(Spool::region_of(&pending[0].0).as_deref(), Some("test-c"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn crash_without_consent_needs_the_region_policy() {
    let (server, _) = ingest(true);
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    // test-a does not keep crashes without consent: 403 and nothing stored.
    for consent in [&[][..], &[(CONSENT_HEADER, "none")][..]] {
        let r = post(&mut t, CRASH_PATH, crash_upload(1), consent);
        assert_eq!(r.status, 403);
    }
    assert!(server.store().crashes().is_empty());
    assert_eq!(server.store().refused_crashes, 2);
    // With crash consent it is kept; test-b's signed policy keeps one without consent.
    let r = post(
        &mut t,
        CRASH_PATH,
        crash_upload(2),
        &[(CONSENT_HEADER, "crashes")],
    );
    assert_eq!(r.status, 200);
    let r = post(
        &mut t,
        CRASH_PATH,
        crash_upload(3),
        &[(REGION_HEADER, "test-b")],
    );
    assert_eq!(r.status, 200);
    let store = server.store();
    assert_eq!(store.region("test-a").crashes.len(), 1);
    assert_eq!(store.region("test-b").crashes.len(), 1);

    // The client does not spool a crash ingest refused for consent: retrying cannot help.
    struct Refuse;
    impl Transport for Refuse {
        fn send(&mut self, _: &Request) -> Result<Response, TelemetryError> {
            Ok(Response {
                status: 403,
                body: Vec::new(),
            })
        }
    }
    let dir = temp("refused-crash");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut up = Uploader::new(Box::new(Refuse), Some(spool.clone()));
    let upload: CrashUpload = serde_json::from_slice(&crash_upload(4)).unwrap();
    assert_eq!(
        up.upload_crash(Consent::Crashes, &upload),
        Err(TelemetryError::NoConsent)
    );
    assert!(spool.pending().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn requests_declare_consent_and_region() {
    let (server, _) = ingest(false);
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut c = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings {
            consent: Consent::Full,
            upload: true,
            ..TelemetrySettings::default()
        },
        BuildId(0xb1),
        SessionId(1),
    );
    c.set_account(None, "test-b");
    c.set_uploader(Uploader::new(
        Box::new(Recorder {
            inner: HttpTransport::loopback(server.addr()).unwrap(),
            log: log.clone(),
        }),
        None,
    ));
    start(&c, 0.0);
    c.tick(100.0, |_, _| Ok(()));
    let headers = log.lock().unwrap().clone();
    assert_eq!(headers.len(), 1);
    assert_eq!(
        headers[0],
        [
            (CONSENT_HEADER.to_string(), "full".to_string()),
            (REGION_HEADER.to_string(), "test-b".to_string())
        ]
    );
    assert_eq!(server.store().region("test-b").events.len(), 1);
}

#[test]
fn a_spooled_batch_keeps_its_region() {
    let (server, _) = ingest(false);
    let dir = temp("spool-region");
    let mut c = client(&server, Consent::Full, Some(Spool::open(&dir, 8).unwrap()));
    c.set_account(None, "test-b");
    start(&c, 0.0);
    // Offline: the batch is spooled under test-b.
    server.fail_next(1);
    let report = c.tick(100.0, |_, _| Ok(())).upload.unwrap();
    assert_eq!(report.spooled, 1);
    // The next session is in test-a; the spooled batch still goes to test-b.
    c.set_account(None, "test-a");
    start(&c, 200.0);
    let report = c.tick(300.0, |_, _| Ok(())).upload.unwrap();
    assert_eq!((report.spool_sent, report.batches_sent), (1, 1));
    let store = server.store();
    assert_eq!(store.region("test-b").events.len(), 1);
    assert_eq!(store.region("test-a").events.len(), 1);
    assert_eq!(store.region("test-b").events[0].event.time_s, 0.0);
    // A spool file from before TELE-10 has no region and goes to the home region.
    let old = Spool::open(&dir, 8).unwrap();
    let path = old.push(SpoolKind::Events, &encode_one(&c, 400.0)).unwrap();
    assert_eq!(Spool::region_of(&path), None);
    c.tick(500.0, |_, _| Ok(()));
    assert_eq!(server.store().region("test-a").events.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// One session start as a batch body.
fn encode_one(c: &TelemetryClient, t: f64) -> Vec<u8> {
    let sink = BatchingSink::new(c.registry().clone(), Consent::Full);
    let e = c
        .registry()
        .event(
            "session.start",
            t,
            SessionId(1),
            None,
            BuildId(0xb1),
            &[("mode", Prop::Str("mission".into()))],
        )
        .unwrap();
    assert!(sink.emit(e));
    encode_batch(&sink, BATCH_BYTES).0
}

#[test]
fn region_change_moves_the_ring_to_the_old_region() {
    let (server, _) = ingest(false);
    // With a spool, what the ring holds is spooled under the old region and sent there.
    let dir = temp("ring-region");
    let mut c = client(&server, Consent::Full, Some(Spool::open(&dir, 8).unwrap()));
    c.set_account(None, "test-b");
    start(&c, 0.0);
    start(&c, 1.0);
    c.set_account(None, "test-a");
    assert!(c.sink().is_empty());
    start(&c, 2.0);
    c.tick(100.0, |_, _| Ok(()));
    let store = server.store();
    assert_eq!(store.region("test-b").events.len(), 2);
    assert_eq!(store.region("test-a").events.len(), 1);
    let _ = std::fs::remove_dir_all(dir);

    // Without a spool they are dropped rather than sent under the new region.
    let (server, _) = ingest(false);
    let mut c = client(&server, Consent::Full, None);
    c.set_account(None, "test-b");
    start(&c, 0.0);
    c.set_account(None, "test-a");
    assert!(c.sink().is_empty());
    c.tick(100.0, |_, _| Ok(()));
    assert!(server.store().events().is_empty());

    // Events from before any region go with the first one.
    let (server, _) = ingest(false);
    let mut c = client(&server, Consent::Full, None);
    start(&c, 0.0);
    c.set_account(None, "test-b");
    c.tick(100.0, |_, _| Ok(()));
    assert_eq!(server.store().region("test-b").events.len(), 1);
}

#[test]
fn expire_keeps_each_region_to_its_retention() {
    let (server, now) = ingest(true);
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let full = (CONSENT_HEADER, "full");
    post(&mut t, EVENTS_PATH, mixed_batch(), &[full]);
    post(&mut t, CRASH_PATH, crash_upload(1), &[full]);
    post(
        &mut t,
        CRASH_PATH,
        crash_upload(2),
        &[full, (REGION_HEADER, "test-b")],
    );
    let t0 = now.load(Ordering::Relaxed);
    // Just inside a day nothing goes; at a day the events go; crashes stay three days.
    assert_eq!(server.expire(t0 + DAY - 1), (0, 0));
    assert_eq!(server.expire(t0 + DAY), (3, 0));
    let store = server.store();
    assert!(store.events().is_empty());
    assert_eq!(store.crashes().len(), 2);
    assert_eq!(server.expire(t0 + 3 * DAY), (0, 2));
    assert!(server.store().crashes().is_empty());
}

#[test]
fn policy_document_refusals() {
    let refused = |text: &str, why: &str| {
        assert!(
            matches!(
                RegionPolicies::from_ron(text),
                Err(TelemetryError::Policy(_))
            ),
            "{why}"
        );
    };
    let entry = |region: &str, extra: &str| {
        format!("(region: {region:?}, crash_retention_days: 1, event_retention_days: 1{extra})")
    };
    let doc = |entries: &[String]| format!("(regions: [{}])", entries.join(", "));
    refused(&doc(&[entry("eu", ""), entry("eu", "")]), "listed twice");
    refused(&doc(&[entry("EU", "")]), "not a region id");
    refused(
        &doc(&["(region: \"eu\", crash_retention_days: 0, event_retention_days: 1)".into()]),
        "zero days",
    );
    refused(
        &doc(&[entry("eu", ", crashes_without_consent: true")]),
        "legitimate interest with no approver",
    );
    refused(
        &doc(&[entry("eu", ", kept_forever: true")]),
        "unknown field",
    );
    // Signed off, it reads.
    let ok = doc(&[entry(
        "eu",
        ", crashes_without_consent: true, approved_by: \"A Person\", approved_on: \"2026-11-02\"",
    )]);
    assert!(
        RegionPolicies::from_ron(&ok)
            .unwrap()
            .get("eu")
            .unwrap()
            .crashes_without_consent
    );

    // An ingest will not start for a home region the document does not name.
    let policies = RegionPolicies::from_ron(&doc(&[entry("eu", "")])).unwrap();
    for home in ["us", "", "EU"] {
        let config = IngestConfig::new(registry(), SymbolIndex::new(), policies.clone(), home);
        assert!(
            matches!(
                IngestServer::start_with(config),
                Err(TelemetryError::Policy(_))
            ),
            "{home:?}"
        );
    }
    let empty = RegionPolicies::from_ron("(regions: [])").unwrap();
    let config = IngestConfig::new(registry(), SymbolIndex::new(), empty, "eu");
    assert!(IngestServer::start_with(config).is_err());
}
