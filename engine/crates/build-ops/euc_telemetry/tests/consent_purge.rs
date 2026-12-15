//! Purging on consent withdrawal (TELE-15): any change of consent, the kill switch included,
//! applies the one spool rule at once, a spool is purged when it is attached, every send and
//! spool write reads consent again, and nothing from before a withdrawal is sent after the
//! player consents again. Rules: reviews/tele15-expansion-review.md.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_reflect::settings::SettingValue;
use euc_telemetry::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-tele15-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn registry() -> Arc<EventRegistry> {
    Arc::new(EventRegistry::engine().unwrap())
}

fn server() -> IngestServer {
    IngestServer::start(registry(), SymbolIndex::new()).unwrap()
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

fn client(server: &IngestServer, consent: Consent, spool: &Spool) -> TelemetryClient {
    let mut c = bare_client(consent);
    let transport = HttpTransport::loopback(server.addr()).unwrap();
    c.set_uploader(Uploader::new(Box::new(transport), Some(spool.clone())));
    c
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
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

fn crash_body() -> Vec<u8> {
    serde_json::to_vec(&CrashUpload {
        build_id: BuildId(0xb1).to_string(),
        session: Some(1),
        gpu: "Test GPU".into(),
        message: "stopped".into(),
        frames: vec!["main".into()],
        recent_spans: Vec::new(),
        modules: Vec::new(),
    })
    .unwrap()
}

/// The event names in a spooled batch file.
fn names_in(path: &Path) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect()
}

fn kinds(spool: &Spool) -> Vec<SpoolKind> {
    spool.pending().into_iter().map(|(_, k)| k).collect()
}

fn start(c: &TelemetryClient, t: f64) {
    assert!(c
        .emit("session.start", t, &[("mode", Prop::Str("mission".into()))])
        .unwrap());
}

#[test]
fn withdrawing_consent_purges_the_spool_at_once() {
    let server = server();
    let dir = temp("withdraw");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut c = client(&server, Consent::Full, &spool);
    start(&c, 0.0);
    server.fail_next(1);
    assert_eq!(c.tick(100.0, ok).upload.unwrap().spooled, 1);
    spool.push(SpoolKind::Crash, &crash_body()).unwrap();
    assert_eq!(kinds(&spool), [SpoolKind::Events, SpoolKind::Crash]);

    // The withdrawal itself removes both, before any tick.
    c.apply_settings(settings(Consent::None));
    assert!(spool.pending().is_empty());

    // Consenting again sends nothing from before.
    c.apply_settings(settings(Consent::Full));
    let report = c.tick(200.0, ok).upload.unwrap();
    assert_eq!(report.spool_sent, 0);
    let store = server.store();
    assert!(store.events().is_empty());
    assert!(store.crashes().is_empty());
    assert!(store.region("local").events.is_empty());
    assert!(store.region("local").crashes.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn lowering_to_crashes_keeps_only_crash_events_in_the_spool() {
    let server = server();
    let dir = temp("crashes");
    let spool = Spool::open(&dir, 8).unwrap();
    let batch = spool.push(SpoolKind::Events, &mixed_batch()).unwrap();
    spool.push(SpoolKind::Crash, &crash_body()).unwrap();
    let mut c = client(&server, Consent::Full, &spool);
    assert_eq!(names_in(&batch).len(), 3);
    c.apply_settings(settings(Consent::Crashes));
    assert_eq!(names_in(&batch), ["crash"]);
    assert_eq!(kinds(&spool), [SpoolKind::Events, SpoolKind::Crash]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_kill_switch_purges_the_spool() {
    let seed = [3u8; 32];
    let server = server();
    let dir = temp("kill");
    let spool = Spool::open(&dir.join("spool"), 8).unwrap();
    let mut c = client(&server, Consent::Full, &spool);
    c.set_config_cache(ConfigCache::new(
        public_key(&seed),
        Some(dir.join("config.ron")),
    ));
    let upload = |on: bool, generation: u64| {
        let doc = RemoteConfig {
            generation,
            crashes_without_consent: Vec::new(),
            entries: vec![ConfigEntry {
                cvar: UPLOAD_KEY.into(),
                value: SettingValue::Bool(on),
                rollout_percent: 100,
                region: None,
                build_min: None,
                builds: Vec::new(),
            }],
        };
        SignedConfig::sign(&doc, &seed).unwrap().to_bytes().unwrap()
    };
    spool.push(SpoolKind::Events, &mixed_batch()).unwrap();
    spool.push(SpoolKind::Crash, &crash_body()).unwrap();
    server.set_config(upload(false, 1));
    // The fetch comes before the flush in a tick, so the spool is purged before it could send.
    let report = c.tick(0.0, ok);
    assert!(report.config.unwrap().is_ok());
    assert_eq!(c.consent(), Consent::None);
    assert!(spool.pending().is_empty());
    assert!(server.store().events().is_empty());
    assert!(server.store().crashes().is_empty());

    // Turning it off again restores nothing.
    server.set_config(upload(true, 2));
    let _ = c.tick(61.0, ok);
    assert_eq!(c.consent(), Consent::Full);
    let _ = c.tick(122.0, ok);
    assert!(server.store().events().is_empty());
    assert!(server.store().crashes().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// Lowers the sink's consent to `none` on the first request, as another thread would, then
/// fails it or forwards it.
struct Withdraws {
    sink: Arc<Mutex<Option<Arc<BatchingSink>>>>,
    inner: Option<HttpTransport>,
    sent: Arc<Mutex<usize>>,
}

impl Transport for Withdraws {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        *self.sent.lock().unwrap() += 1;
        if let Some(sink) = self.sink.lock().unwrap().take() {
            sink.set_consent(Consent::None);
        }
        match &mut self.inner {
            Some(t) => t.send(request),
            None => Err(TelemetryError::Transport("offline".into())),
        }
    }
}

fn withdrawing(
    consent: Consent,
    spool: &Spool,
    inner: Option<HttpTransport>,
) -> (TelemetryClient, Arc<Mutex<usize>>) {
    let mut c = bare_client(consent);
    let slot = Arc::new(Mutex::new(None));
    let sent = Arc::new(Mutex::new(0));
    c.set_uploader(Uploader::new(
        Box::new(Withdraws {
            sink: slot.clone(),
            inner,
            sent: sent.clone(),
        }),
        Some(spool.clone()),
    ));
    *slot.lock().unwrap() = Some(c.sink().clone());
    (c, sent)
}

#[test]
fn a_failure_after_withdrawal_is_not_spooled() {
    let dir = temp("in-flight");
    let spool = Spool::open(&dir, 8).unwrap();
    let (mut c, sent) = withdrawing(Consent::Full, &spool, None);
    start(&c, 0.0);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!(*sent.lock().unwrap(), 1);
    assert_eq!(report.spooled, 0);
    assert!(spool.pending().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_flush_stops_when_consent_drops_mid_flush() {
    let server = server();
    let dir = temp("mid-flush");
    let spool = Spool::open(&dir, 8).unwrap();
    spool.push(SpoolKind::Events, &mixed_batch()).unwrap();
    spool.push(SpoolKind::Events, &mixed_batch()).unwrap();
    let (mut c, sent) = withdrawing(
        Consent::Full,
        &spool,
        Some(HttpTransport::loopback(server.addr()).unwrap()),
    );
    let report = c.tick(100.0, ok).upload.unwrap();
    // The first request was already on the wire; the second is never sent.
    assert_eq!(*sent.lock().unwrap(), 1);
    assert_eq!(report.spool_sent, 1);
    assert_eq!(report.spooled, 0);
    assert_eq!(spool.pending().len(), 1, "nothing new spooled");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_crash_not_kept_after_withdrawal_keeps_its_local_report() {
    let dir = temp("local-report");
    let reports = dir.join("crashes");
    let mut report = euc_diagnostics::CrashReport::new(
        euc_diagnostics::CrashKind::Panic,
        "stopped",
        vec!["main".into()],
    );
    report.build_id = BuildId(0xb1).to_string();
    report.session = "3".into();
    report.write(&reports.join("3")).unwrap();
    let spool = Spool::open(&dir.join("spool"), 8).unwrap();
    let (mut c, sent) = withdrawing(Consent::Crashes, &spool, None);
    let result = c.upload_crash_reports(&reports, "Test GPU", &[]);
    assert_eq!(result, Err(TelemetryError::NoConsent));
    assert_eq!(*sent.lock().unwrap(), 1);
    assert!(
        spool.pending().is_empty(),
        "not spooled after the withdrawal"
    );
    assert_eq!(
        find_reports(&reports).unwrap().len(),
        1,
        "the local report stays"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn attaching_an_uploader_purges_an_old_spool() {
    let server = server();
    let dir = temp("attach");
    {
        let spool = Spool::open(&dir, 8).unwrap();
        let mut c = client(&server, Consent::Full, &spool);
        start(&c, 0.0);
        server.fail_next(1);
        assert_eq!(c.tick(100.0, ok).upload.unwrap().spooled, 1);
        spool.push(SpoolKind::Crash, &crash_body()).unwrap();
    }
    // The next run starts at none: attaching the spool purges it before any flush.
    let spool = Spool::open(&dir, 8).unwrap();
    assert_eq!(spool.pending().len(), 2);
    let _c = client(&server, Consent::None, &spool);
    assert!(spool.pending().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_quick_full_crashes_full_sends_no_old_perf_events() {
    let server = server();
    let dir = temp("quick");
    let spool = Spool::open(&dir, 8).unwrap();
    spool.push(SpoolKind::Events, &mixed_batch()).unwrap();
    let mut c = client(&server, Consent::Full, &spool);
    assert!(c
        .emit(
            "perf.hitch",
            1.0,
            &[
                ("frame_ms", Prop::Float(40.0)),
                ("budget_ms", Prop::Float(16.0)),
                ("cell", Prop::Int(0)),
            ],
        )
        .unwrap());
    c.apply_settings(settings(Consent::Crashes));
    c.apply_settings(settings(Consent::Full));
    let _ = c.tick(100.0, ok);
    let reg = registry();
    let names: Vec<String> = server
        .store()
        .events()
        .iter()
        .map(|e| reg.schema(e.name).unwrap().name.clone())
        .collect();
    assert_eq!(names, ["crash"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unchanged_consent_does_not_touch_the_spool() {
    let server = server();
    let dir = temp("unchanged");
    let spool = Spool::open(&dir, 8).unwrap();
    let batch = spool.push(SpoolKind::Events, &mixed_batch()).unwrap();
    let mut c = client(&server, Consent::Crashes, &spool);
    assert_eq!(names_in(&batch), ["crash"], "purged once, when attached");
    let modified = std::fs::metadata(&batch).unwrap().modified().unwrap();
    let tmp = dir.join("00000000000000000099-events.tmp");
    std::fs::write(&tmp, b"partial").unwrap();
    c.apply_settings(settings(Consent::Crashes));
    assert!(tmp.exists(), "no purge ran");
    assert_eq!(
        std::fs::metadata(&batch).unwrap().modified().unwrap(),
        modified
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn withdrawing_removes_tmp_files() {
    let server = server();
    let dir = temp("tmp");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut c = client(&server, Consent::Full, &spool);
    let tmp = dir.join("00000000000000000007-events.tmp");
    std::fs::write(&tmp, b"partial").unwrap();
    c.apply_settings(settings(Consent::Crashes));
    assert!(!tmp.exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// Answers a compressed batch with 415 after lowering the sink's consent, as a withdrawal on
/// another thread during that request would.
struct WithdrawsOn415 {
    sink: Arc<Mutex<Option<Arc<BatchingSink>>>>,
    sent: Arc<Mutex<Vec<String>>>,
}

impl Transport for WithdrawsOn415 {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        self.sent.lock().unwrap().push(request.content_type.clone());
        if let Some(sink) = self.sink.lock().unwrap().take() {
            sink.set_consent(Consent::None);
        }
        Ok(Response {
            status: 415,
            body: Vec::new(),
        })
    }
}

#[test]
fn no_json_resend_after_a_withdrawal_during_a_415() {
    let dir = temp("json-415");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut c = bare_client(Consent::Full);
    let slot = Arc::new(Mutex::new(None));
    let sent = Arc::new(Mutex::new(Vec::new()));
    c.set_uploader(Uploader::new(
        Box::new(WithdrawsOn415 {
            sink: slot.clone(),
            sent: sent.clone(),
        }),
        Some(spool.clone()),
    ));
    *slot.lock().unwrap() = Some(c.sink().clone());
    start(&c, 0.0);
    let report = c.tick(100.0, ok).upload.unwrap();
    assert_eq!(
        *sent.lock().unwrap(),
        [BATCH_ZSTD_CONTENT_TYPE],
        "no JSON resend"
    );
    assert_eq!(report.spooled, 0);
    assert!(spool.pending().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
