//! Consent and region checks at ingest (TELE-10): events beyond the declared consent are dropped,
//! each residency region's data is kept apart, an unserved region is refused with 421 and a bad
//! header with 400, crash uploads need crash consent, spooled files and held events keep their
//! region, an invalid region pauses uploads, and each region's retention is applied.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_reflect::settings::SettingValue;
use euc_telemetry::*;

const DAY: u64 = 86_400;
const GAME: &str = "test-game";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-tele10-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn registry() -> Arc<EventRegistry> {
    Arc::new(EventRegistry::engine().unwrap())
}

fn entry(region: &str) -> RegionPolicy {
    RegionPolicy {
        region: region.into(),
        crash_retention_days: 3,
        event_retention_days: 1,
        approved_by: "test fixture".into(),
        approved_on: "2026-11-02".into(),
        document: "test fixture".into(),
        crashes_without_consent: false,
    }
}

fn policies() -> RegionPolicies {
    RegionPolicies::new(
        GAME,
        vec![entry("test-a"), entry("test-b"), entry("test-c")],
    )
    .unwrap()
}

/// An ingest serving `test-a` (home) and `test-b`, not `test-c`, with a clock the test moves.
fn ingest() -> (IngestServer, Arc<AtomicU64>) {
    let now = Arc::new(AtomicU64::new(1_000 * DAY));
    let clock = now.clone();
    let config = IngestConfig::new(
        registry(),
        SymbolIndex::new(),
        policies(),
        GAME,
        &["test-a", "test-b"],
        "test-a",
    )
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

fn request(path: &str, body: Vec<u8>, headers: &[(&str, &str)]) -> Request {
    let content_type = if path == EVENTS_PATH {
        BATCH_CONTENT_TYPE
    } else {
        "application/json"
    };
    let mut r = Request::post(path, content_type, body);
    for (k, v) in headers {
        r = r.with_header(k, v);
    }
    r
}

fn post(t: &mut HttpTransport, path: &str, body: Vec<u8>, headers: &[(&str, &str)]) -> Response {
    t.send(&request(path, body, headers)).unwrap()
}

fn crash_upload(session: u64) -> Vec<u8> {
    serde_json::to_vec(&CrashUpload {
        build_id: BuildId(0xb1).to_string(),
        session: Some(session),
        gpu: "Test GPU".into(),
        message: "stopped".into(),
        frames: vec!["main".into()],
        recent_spans: Vec::new(),
        modules: Vec::new(),
    })
    .unwrap()
}

/// Each request's content type and headers, in order.
type Log = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;

/// Forwards to the loopback ingest and logs each request.
struct Recorder {
    inner: HttpTransport,
    log: Log,
}

impl Transport for Recorder {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        self.log
            .lock()
            .unwrap()
            .push((request.content_type.clone(), request.headers.clone()));
        self.inner.send(request)
    }
}

fn settings(consent: Consent) -> TelemetrySettings {
    TelemetrySettings {
        consent,
        upload: true,
        ..TelemetrySettings::default()
    }
}

fn bare_client(consent: Consent) -> TelemetryClient {
    TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings(consent),
        BuildId(0xb1),
        SessionId(1),
    )
}

fn client(server: &IngestServer, consent: Consent, spool: Option<Spool>) -> TelemetryClient {
    let mut c = bare_client(consent);
    let transport = HttpTransport::loopback(server.addr()).unwrap();
    c.set_uploader(Uploader::new(Box::new(transport), spool));
    c
}

fn recorded(server: &IngestServer, consent: Consent) -> (TelemetryClient, Log) {
    let log = Log::default();
    let mut c = bare_client(consent);
    c.set_uploader(Uploader::new(
        Box::new(Recorder {
            inner: HttpTransport::loopback(server.addr()).unwrap(),
            log: log.clone(),
        }),
        None,
    ));
    (c, log)
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
}

fn start(c: &TelemetryClient, t: f64) {
    assert!(c
        .emit("session.start", t, &[("mode", Prop::Str("mission".into()))])
        .unwrap());
}

fn crash(c: &TelemetryClient, t: f64) {
    assert!(c
        .emit(
            "crash",
            t,
            &[
                ("top_frame", Prop::Str("main".into())),
                ("frames", Prop::Int(1))
            ]
        )
        .unwrap());
}

/// The event names stored in a region with their times, in time order.
fn stored(server: &IngestServer, region: &str) -> Vec<(String, f64)> {
    let reg = registry();
    let mut out: Vec<(String, f64)> = server
        .store()
        .region(region)
        .events
        .iter()
        .map(|e| {
            (
                reg.schema(e.event.name).unwrap().name.clone(),
                e.event.time_s,
            )
        })
        .collect();
    out.sort_by(|x, y| x.1.total_cmp(&y.1));
    out
}

fn named(list: &[(&str, f64)]) -> Vec<(String, f64)> {
    list.iter().map(|(n, t)| (n.to_string(), *t)).collect()
}

#[test]
fn ingest_drops_events_beyond_the_declared_consent() {
    let (server, _) = ingest();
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
    assert_eq!(stored(&server, "test-a"), named(&[("crash", 0.0)]));
    assert_eq!(server.store().refused_consent, 2);
    // No consent header, `none`, an unknown level and a value in the wrong case each keep
    // nothing, and still answer 200 so a client does not resend.
    for headers in [
        &[][..],
        &[(CONSENT_HEADER, "none")][..],
        &[(CONSENT_HEADER, "everything")][..],
        &[(CONSENT_HEADER, "FULL")][..],
    ] {
        assert_eq!(
            post(&mut t, EVENTS_PATH, mixed_batch(), headers).status,
            200
        );
    }
    let store = server.store();
    assert_eq!(store.events().len(), 1);
    assert_eq!(store.refused_consent, 2 + 12);
    // Header names match in any case.
    post(
        &mut t,
        EVENTS_PATH,
        mixed_batch(),
        &[("euc-telemetry-consent", "full")],
    );
    assert_eq!(server.store().region("test-a").events.len(), 4);
}

#[test]
fn ingest_routes_by_region_and_refuses_unserved_regions() {
    let (server, _) = ingest();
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
    assert_eq!(store.region("test-a").defaulted, 1);
    assert_eq!(store.region("test-b").defaulted, 0);
    assert!(store.region("test-a").events[3..]
        .iter()
        .all(|e| e.defaulted));
    assert!(!store.region("test-a").events[0].defaulted);
    // A region in the document but not served here is 421, and nothing is stored.
    for path in [EVENTS_PATH, CRASH_PATH] {
        let r = post(
            &mut t,
            path,
            mixed_batch(),
            &[full, (REGION_HEADER, "test-c")],
        );
        assert_eq!(r.status, 421, "{path}");
    }
    let store = server.store();
    assert_eq!(store.events().len(), 9);
    assert!(store.crashes().is_empty());
    assert_eq!(store.misdirected, 2);
    assert_eq!(
        store.regions.keys().collect::<Vec<_>>(),
        ["test-a", "test-b"]
    );

    // A client whose region is not served spools its batch under that region and keeps it.
    let dir = temp("misdirected");
    let mut c = client(&server, Consent::Full, Some(Spool::open(&dir, 8).unwrap()));
    c.set_account(None, "test-c").unwrap();
    start(&c, 0.0);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!((report.batches_sent, report.spooled), (0, 1));
    let pending = Spool::open(&dir, 8).unwrap().pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(Spool::region_of(&pending[0].0).as_deref(), Some("test-c"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_large_upload_to_an_unserved_region_receives_the_421() {
    let (server, _) = ingest();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let full = (CONSENT_HEADER, "full");
    // The body is read before the refusal, so the client gets the 421, not a reset.
    for _ in 0..20 {
        let r = t.send(&request(
            EVENTS_PATH,
            vec![b' '; 200 * 1024],
            &[full, (REGION_HEADER, "test-c")],
        ));
        assert_eq!(r.unwrap().status, 421);
    }
    let r = t.send(&request(
        CRASH_PATH,
        vec![b' '; 4 * 1024 * 1024],
        &[full, (REGION_HEADER, "test-c")],
    ));
    assert_eq!(r.unwrap().status, 421);
    // Past the cap the region still answers first; a served region gets the 413.
    let big = vec![b' '; MAX_BATCH_BYTES + 1];
    let r = t.send(&request(
        EVENTS_PATH,
        big.clone(),
        &[full, (REGION_HEADER, "test-c")],
    ));
    assert!(matches!(r, Ok(Response { status: 421, .. }) | Err(_)));
    let r = t.send(&request(
        EVENTS_PATH,
        big,
        &[full, (REGION_HEADER, "test-a")],
    ));
    assert!(matches!(r, Ok(Response { status: 413, .. }) | Err(_)));
    assert!(server.store().events().is_empty());
}

#[test]
fn unserved_region_does_not_trigger_the_json_fallback() {
    let (server, _) = ingest();
    let (mut c, log) = recorded(&server, Consent::Full);
    c.set_account(None, "test-c").unwrap();
    start(&c, 0.0);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert!(!report.json_fallback);
    let log = log.lock().unwrap().clone();
    assert_eq!(log.len(), 1, "one request on the wire");
    assert_eq!(log[0].0, BATCH_ZSTD_CONTENT_TYPE);
    assert_eq!(server.store().misdirected, 1);
}

#[test]
fn bad_headers_are_refused() {
    let (server, _) = ingest();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let full = (CONSENT_HEADER, "full");
    let cases: [&[(&str, &str)]; 5] = [
        &[full, (CONSENT_HEADER, "none")],
        &[(CONSENT_HEADER, "none"), full],
        &[full, (REGION_HEADER, "test-a"), (REGION_HEADER, "test-b")],
        &[full, (REGION_HEADER, "TEST-A")],
        &[full, (REGION_HEADER, "BAD REGION")],
    ];
    for headers in cases {
        for path in [EVENTS_PATH, CRASH_PATH] {
            let r = post(&mut t, path, mixed_batch(), headers);
            assert_eq!(r.status, 400, "{headers:?} {path}");
        }
    }
    let store = server.store();
    assert!(store.events().is_empty() && store.crashes().is_empty());
    assert_eq!(store.bad_headers, 10);
    // A header name or value that cannot be written is refused before anything is sent.
    let before = server.store().requests;
    for headers in [
        &[
            full,
            (REGION_HEADER, "test-b\r\nEuc-Telemetry-Region: test-a"),
        ][..],
        &[(CONSENT_HEADER, "full\n")][..],
        &[("Bad:Name", "x")][..],
        &[(REGION_HEADER, "tést")][..],
    ] {
        let r = t.send(&request(EVENTS_PATH, mixed_batch(), headers));
        assert!(
            matches!(r, Err(TelemetryError::Transport(_))),
            "{headers:?}"
        );
    }
    let r = t.send(&Request::post(
        EVENTS_PATH,
        "application/json\r\nX: y",
        mixed_batch(),
    ));
    assert!(matches!(r, Err(TelemetryError::Transport(_))));
    assert_eq!(server.store().requests, before, "nothing reached the wire");
}

#[test]
fn crash_needs_crash_consent() {
    let (server, _) = ingest();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    for consent in [&[][..], &[(CONSENT_HEADER, "none")][..]] {
        let r = post(&mut t, CRASH_PATH, crash_upload(1), consent);
        assert_eq!(r.status, 403);
    }
    assert!(server.store().crashes().is_empty());
    assert_eq!(server.store().refused_crashes, 2);
    let r = post(
        &mut t,
        CRASH_PATH,
        crash_upload(2),
        &[(CONSENT_HEADER, "crashes")],
    );
    assert_eq!(r.status, 200);
    assert_eq!(server.store().region("test-a").crashes.len(), 1);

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
    // A spooled crash it refuses is removed, and the spool carries on to the next file.
    spool.push(SpoolKind::Crash, &crash_upload(5)).unwrap();
    spool.push(SpoolKind::Crash, &crash_upload(6)).unwrap();
    let sink = BatchingSink::new(registry(), Consent::Crashes);
    let report = up.flush(&sink, 0.0);
    assert_eq!(report.spool_sent, 2);
    assert!(spool.pending().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn requests_declare_consent_and_region() {
    let (server, _) = ingest();
    let (mut c, log) = recorded(&server, Consent::Full);
    c.set_account(None, "test-b").unwrap();
    start(&c, 0.0);
    c.tick(100.0, ok);
    let log = log.lock().unwrap().clone();
    assert_eq!(log.len(), 1);
    assert_eq!(
        log[0].1,
        [
            (CONSENT_HEADER.to_string(), "full".to_string()),
            (REGION_HEADER.to_string(), "test-b".to_string())
        ]
    );
    assert_eq!(server.store().region("test-b").events.len(), 1);
}

#[test]
fn invalid_region_pauses_uploads() {
    let (server, _) = ingest();
    let dir = temp("paused");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut c = client(&server, Consent::Full, Some(spool.clone()));
    c.set_account(None, "test-b").unwrap();
    for bad in [
        "EU-West",
        "eu west",
        "-eu",
        "test-b\r\n",
        "0123456789abcdefg",
    ] {
        assert!(matches!(
            c.set_account(None, bad),
            Err(TelemetryError::BadRegion(_))
        ));
        assert!(c.region_paused());
    }
    start(&c, 0.0);
    let report = c.tick(100.0, ok);
    assert!(report.upload.is_none() && report.config.is_none());
    assert_eq!(server.store().requests, 0, "nothing sent, nothing in home");
    assert!(spool.pending().is_empty(), "the ring keeps it");
    assert_eq!(c.sink().len(), 1);
    let crashes = temp("paused-crashes");
    assert!(matches!(
        c.upload_crash_reports(&crashes, "Test GPU", &[]),
        Err(TelemetryError::BadRegion(_))
    ));
    // A valid region resumes.
    c.set_account(None, "test-b").unwrap();
    assert!(!c.region_paused());
    c.tick(200.0, ok);
    assert_eq!(stored(&server, "test-b"), named(&[("session.start", 0.0)]));
    assert!(server.store().region("test-a").events.is_empty());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(crashes);
}

#[test]
fn a_spooled_batch_keeps_its_region() {
    let (server, _) = ingest();
    let dir = temp("spool-region");
    let mut c = client(&server, Consent::Full, Some(Spool::open(&dir, 8).unwrap()));
    c.set_account(None, "test-b").unwrap();
    start(&c, 0.0);
    // Offline: the batch is spooled under test-b.
    server.fail_next(1);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!(report.spooled, 1);
    // The account's region is now test-a; the spooled batch still goes to test-b.
    c.set_account(None, "test-a").unwrap();
    start(&c, 200.0);
    let report = c.tick(300.0, ok).upload.unwrap();
    assert_eq!((report.spool_sent, report.batches_sent), (1, 1));
    assert_eq!(stored(&server, "test-b"), named(&[("session.start", 0.0)]));
    assert_eq!(
        stored(&server, "test-a"),
        named(&[("session.start", 200.0)])
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_spooled_crash_keeps_its_region() {
    let (server, _) = ingest();
    let dir = temp("crash-region");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut up = Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        Some(spool.clone()),
    );
    let sink = BatchingSink::new(registry(), Consent::Crashes);
    up.set_region(Some("test-b"), &sink);
    let upload: CrashUpload = serde_json::from_slice(&crash_upload(7)).unwrap();
    server.fail_next(1);
    assert!(up.upload_crash(Consent::Crashes, &upload).is_err());
    let pending = spool.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].1, SpoolKind::Crash);
    assert_eq!(Spool::region_of(&pending[0].0).as_deref(), Some("test-b"));
    // Sent later, under test-b, while the uploader is now in test-a.
    up.set_region(Some("test-a"), &sink);
    let report = up.flush(&sink, 0.0);
    assert_eq!(report.spool_sent, 1);
    let store = server.store();
    assert_eq!(store.region("test-b").crashes.len(), 1);
    assert!(store.region("test-a").crashes.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn legacy_spool_names_still_send() {
    let (server, _) = ingest();
    let dir = temp("legacy");
    let spool = Spool::open(&dir, 8).unwrap();
    // A file written before TELE-10 has no region and goes to the home region.
    let sink = BatchingSink::new(registry(), Consent::Full);
    let reg = registry();
    let e = reg
        .event(
            "session.start",
            1.0,
            SessionId(1),
            None,
            BuildId(0xb1),
            &[("mode", Prop::Str("mission".into()))],
        )
        .unwrap();
    assert!(sink.emit(e));
    let body = encode_batch(&sink, BATCH_BYTES).0;
    let path = spool.push(SpoolKind::Events, &body).unwrap();
    assert_eq!(Spool::region_of(&path), None);
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        "00000000000000000000-events.json"
    );
    // A spool name whose region is not a region id is removed and never sent.
    let bad = dir.join("00000000000000000099-BAD-events.json");
    std::fs::write(&bad, &body).unwrap();
    assert_eq!(spool.pending().len(), 1);
    assert!(!bad.exists());
    let mut up = Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        Some(spool.clone()),
    );
    up.set_region(Some("test-b"), &sink);
    let report = up.flush(&sink, 0.0);
    assert_eq!(report.spool_sent, 1);
    let store = server.store();
    assert_eq!(store.region("test-a").events.len(), 1);
    assert_eq!(store.region("test-a").defaulted, 1);
    assert!(store.region("test-b").events.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn region_change_without_a_spool_loses_nothing() {
    // With an uploader and no spool: events before the change land in the old region, events
    // after it in the new one, crash events included.
    let (server, _) = ingest();
    let mut c = client(&server, Consent::Full, None);
    c.set_account(None, "test-b").unwrap();
    start(&c, 0.0);
    crash(&c, 1.0);
    c.set_account(None, "test-a").unwrap();
    assert!(c.sink().is_empty(), "held, not in the ring");
    start(&c, 2.0);
    crash(&c, 3.0);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!(
        (report.events_sent, report.refused, report.held_dropped),
        (4, 0, 0)
    );
    assert_eq!(
        stored(&server, "test-b"),
        named(&[("session.start", 0.0), ("crash", 1.0)])
    );
    assert_eq!(
        stored(&server, "test-a"),
        named(&[("session.start", 2.0), ("crash", 3.0)])
    );

    // With no uploader yet: held by the client and handed to the uploader when it is set.
    let (server, _) = ingest();
    let mut c = bare_client(Consent::Crashes);
    c.set_account(None, "test-b").unwrap();
    crash(&c, 0.0);
    c.set_account(None, "test-a").unwrap();
    crash(&c, 1.0);
    c.set_uploader(Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        None,
    ));
    c.tick(100.0, ok);
    assert_eq!(stored(&server, "test-b"), named(&[("crash", 0.0)]));
    assert_eq!(stored(&server, "test-a"), named(&[("crash", 1.0)]));

    // Offline at crash consent with a spool: held crash events are spooled under their region
    // and survive the spool's consent check.
    let (server, _) = ingest();
    let dir = temp("held-offline");
    let mut c = client(
        &server,
        Consent::Crashes,
        Some(Spool::open(&dir, 8).unwrap()),
    );
    c.set_account(None, "test-b").unwrap();
    crash(&c, 0.0);
    c.set_account(None, "test-a").unwrap();
    server.fail_next(1);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!(report.spooled, 1);
    c.tick(200.0, ok);
    assert_eq!(stored(&server, "test-b"), named(&[("crash", 0.0)]));
    let _ = std::fs::remove_dir_all(dir);

    // Events from before any region go with the first one.
    let (server, _) = ingest();
    let mut c = client(&server, Consent::Full, None);
    start(&c, 0.0);
    c.set_account(None, "test-b").unwrap();
    c.tick(100.0, ok);
    assert_eq!(server.store().region("test-b").events.len(), 1);
}

#[test]
fn held_events_survive_a_failed_flush_without_a_spool() {
    let (server, _) = ingest();
    let mut c = client(&server, Consent::Full, None);
    c.set_account(None, "test-b").unwrap();
    crash(&c, 0.0);
    crash(&c, 1.0);
    c.set_account(None, "test-a").unwrap();
    server.fail_next(1);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!((report.events_sent, report.spooled), (0, 0));
    c.tick(200.0, ok);
    assert_eq!(server.store().region("test-b").events.len(), 2);
    assert!(server.store().region("test-a").events.is_empty());
}

#[test]
fn an_interrupted_spool_write_is_cleaned_up() {
    let dir = temp("tmp-files");
    std::fs::write(dir.join("00000000000000000003-events.tmp"), b"{").unwrap();
    std::fs::write(dir.join("00000000000000000004-events.json"), b"{}").unwrap();
    let spool = Spool::open(&dir, 8).unwrap();
    assert!(!dir.join("00000000000000000003-events.tmp").exists());
    assert_eq!(spool.pending().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_correct_client_is_never_refused() {
    let (server, _) = ingest();
    let mut c = client(&server, Consent::Full, None);
    c.set_account(None, "test-b").unwrap();
    start(&c, 0.0);
    crash(&c, 1.0);
    // Consent is lowered between emit and flush, with events held from a region change too.
    c.set_account(None, "test-a").unwrap();
    start(&c, 2.0);
    crash(&c, 3.0);
    c.apply_settings(settings(Consent::Crashes));
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!((report.events_sent, report.refused), (2, 0));
    assert_eq!(server.store().refused_consent, 0);
    assert_eq!(stored(&server, "test-b"), named(&[("crash", 1.0)]));
    assert_eq!(stored(&server, "test-a"), named(&[("crash", 3.0)]));
}

#[test]
fn expire_keeps_each_region_to_its_retention() {
    let (server, now) = ingest();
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
    // An item is kept while younger than its retention and removed at exactly that age.
    assert_eq!(server.expire(t0 + DAY - 1), (0, 0));
    assert_eq!(server.expire(t0 + DAY), (3, 0));
    let store = server.store();
    assert!(store.events().is_empty());
    assert_eq!(store.crashes().len(), 2);
    assert_eq!(server.expire(t0 + 3 * DAY - 1), (0, 0));
    assert_eq!(server.expire(t0 + 3 * DAY), (0, 2));
    assert!(server.store().crashes().is_empty());
}

#[test]
fn crash_free_counts_every_region() {
    let (server, _) = ingest();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let full = (CONSENT_HEADER, "full");
    let start_of = |s: u64| {
        format!(
            r#"{{"events":[{{"name":"session.start","time_s":0,"session":{s},"build":"1","props":{{"mode":"m"}}}}]}}"#
        )
        .into_bytes()
    };
    for (s, region) in [(1, "test-a"), (2, "test-b"), (3, "test-b"), (4, "test-a")] {
        post(
            &mut t,
            EVENTS_PATH,
            start_of(s),
            &[full, (REGION_HEADER, region)],
        );
    }
    post(
        &mut t,
        CRASH_PATH,
        crash_upload(2),
        &[full, (REGION_HEADER, "test-b")],
    );
    post(&mut t, CRASH_PATH, crash_upload(4), &[full]);
    assert_eq!(
        server.crash_free(),
        CrashFree::from_sessions([1, 2, 3, 4].map(SessionId), [2, 4].map(SessionId))
    );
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
    let entry = |region: &str, fields: &str| {
        format!("(region: {region:?}, crash_retention_days: 1, event_retention_days: 1{fields})")
    };
    let signed =
        r#", approved_by: "test fixture", approved_on: "2026-11-02", document: "test fixture""#;
    let doc = |game: &str, entries: &[String]| {
        format!("(game: {game:?}, regions: [{}])", entries.join(", "))
    };
    let ok = doc(GAME, &[entry("eu", signed)]);
    assert_eq!(RegionPolicies::from_ron(&ok).unwrap().game(), GAME);
    refused(&doc("", &[entry("eu", signed)]), "no game");
    refused(
        &doc(GAME, &[entry("eu", signed), entry("eu", signed)]),
        "listed twice",
    );
    refused(&doc(GAME, &[entry("EU", signed)]), "not a region id");
    refused(
        &doc(
            GAME,
            &[format!(
                "(region: \"eu\", crash_retention_days: 0, event_retention_days: 1{signed})"
            )],
        ),
        "zero days",
    );
    refused(&doc(GAME, &[entry("eu", "")]), "unsigned");
    refused(
        &doc(
            GAME,
            &[entry(
                "eu",
                r#", approved_by: "", approved_on: "2026-11-02", document: "x""#,
            )],
        ),
        "empty approver",
    );
    refused(
        &doc(
            GAME,
            &[entry(
                "eu",
                r#", approved_by: "x", approved_on: "2026-02-30", document: "x""#,
            )],
        ),
        "not a real date",
    );
    refused(
        &doc(
            GAME,
            &[entry(
                "eu",
                r#", approved_by: "x", approved_on: "2026-11-02", document: """#,
            )],
        ),
        "empty document",
    );
    refused(
        &doc(
            GAME,
            &[entry("eu", &format!("{signed}, legal_basis: \"consent\""))],
        ),
        "an unknown field: the engine names no legal basis",
    );
    refused("(regions: [])", "no game field");

    // Start is refused for another game, a served region with no entry, an unserved home and
    // no regions at all.
    let policies =
        RegionPolicies::from_ron(&doc(GAME, &[entry("eu", signed), entry("us", signed)])).unwrap();
    let start = |game: &str, serves: &[&str], home: &str| {
        IngestServer::start_with(IngestConfig::new(
            registry(),
            SymbolIndex::new(),
            policies.clone(),
            game,
            serves,
            home,
        ))
    };
    for (game, serves, home) in [
        ("other-game", &["eu"][..], "eu"),
        (GAME, &["eu", "ap"][..], "eu"),
        (GAME, &["eu"][..], "us"),
        (GAME, &[][..], "eu"),
    ] {
        assert!(
            matches!(start(game, serves, home), Err(TelemetryError::Policy(_))),
            "{game} {serves:?} {home}"
        );
    }
    // Entries for regions this ingest does not serve are allowed: one document per game.
    assert!(start(GAME, &["us"], "us").is_ok());
}

/// Answers 400 to every request while `refuse` is set, and passes requests to `inner` otherwise
/// (TELE-22).
struct Refusing {
    inner: HttpTransport,
    refuse: Arc<std::sync::atomic::AtomicBool>,
}

impl Transport for Refusing {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        if self.refuse.load(Ordering::Relaxed) {
            return Ok(Response {
                status: 400,
                body: Vec::new(),
            });
        }
        self.inner.send(request)
    }
}

/// An uploader on the refusing transport with the smallest batches: two session starts each.
fn refusing(
    server: &IngestServer,
    spool: Option<Spool>,
) -> (Uploader, Arc<std::sync::atomic::AtomicBool>) {
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let transport = Refusing {
        inner: HttpTransport::loopback(server.addr()).unwrap(),
        refuse: refuse.clone(),
    };
    (
        Uploader::new(Box::new(transport), spool).with_batch_bytes(1),
        refuse,
    )
}

/// `n` session starts emitted into `sink`, from `t0`.
fn emit_starts(sink: &BatchingSink, t0: f64, n: usize) {
    for i in 0..n {
        let e = registry()
            .event(
                "session.start",
                t0 + i as f64,
                SessionId(1),
                None,
                BuildId(0xb1),
                &[("mode", Prop::Str("mission".into()))],
            )
            .unwrap();
        assert!(sink.emit(e));
    }
}

/// TELE-22 review S3: events held across a region change, with ingest wrongly refusing every
/// batch, lose one batch a flush and keep the rest, which go once ingest accepts again.
#[test]
fn a_wrong_400_drops_one_held_batch_a_flush() {
    let (server, _) = ingest();
    let (mut up, refuse) = refusing(&server, None);
    let sink = BatchingSink::new(registry(), Consent::Full);
    up.set_region(Some("test-b"), &sink);
    emit_starts(&sink, 0.0, 6);
    // Moving to test-a holds the six (three batches) under test-b.
    up.set_region(Some("test-a"), &sink);
    assert_eq!(up.held_events(), 6);
    for k in 1..=2 {
        let r = up.flush(&sink, 60.0 * k as f64);
        assert_eq!((r.rejected, r.batches_sent), (1, 0), "{r:?}");
        assert_eq!(up.held_events(), 6 - 2 * k, "one batch dropped a flush");
    }
    refuse.store(false, Ordering::Relaxed);
    let r = up.flush(&sink, 180.0);
    assert_eq!((r.rejected, r.events_sent), (0, 2), "{r:?}");
    assert_eq!(up.held_events(), 0);
    assert_eq!(server.store().region("test-b").events.len(), 2);
}

/// TELE-22 review S3: with nothing held or spooled, a refused batch from the sink ends the flush:
/// the rest is spooled, or stays in the sink when there is no spool.
#[test]
fn a_wrong_400_drops_one_sink_batch_a_flush() {
    let (server, _) = ingest();
    for spooled in [true, false] {
        let dir = temp(if spooled {
            "sink-400-spool"
        } else {
            "sink-400"
        });
        let spool = spooled.then(|| Spool::open(&dir, 64).unwrap());
        let (mut up, refuse) = refusing(&server, spool.clone());
        let sink = BatchingSink::new(registry(), Consent::Full);
        // Three batches of two.
        emit_starts(&sink, 0.0, 6);
        let r = up.flush(&sink, 0.0);
        assert_eq!((r.rejected, r.batches_sent), (1, 0), "{r:?}");
        if let Some(spool) = &spool {
            assert_eq!(r.spooled, 2, "{r:?}");
            assert_eq!(spool.pending().len(), 2);
            assert_eq!(sink.len(), 0);
        } else {
            assert_eq!(r.spooled, 0, "{r:?}");
            assert_eq!(sink.len(), 4, "kept in the ring");
        }
        refuse.store(false, Ordering::Relaxed);
        let r = up.flush(&sink, 60.0);
        assert_eq!(r.rejected, 0, "{r:?}");
        assert_eq!(r.spool_sent + r.batches_sent, 2, "{r:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
