//! End to end on localhost: the client emits, batches, spools and uploads to the local ingest
//! server; crash reports written by diagnostics are read, uploaded and symbolicated; remote config
//! is fetched, checked and can switch upload off.

use std::path::PathBuf;
use std::sync::Arc;

use euc_reflect::settings::SettingValue;
use euc_telemetry::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-telemetry-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn settings(consent: Consent) -> TelemetrySettings {
    TelemetrySettings {
        consent,
        upload: true,
        ..TelemetrySettings::default()
    }
}

fn client(server: &IngestServer, consent: Consent, spool: Option<Spool>) -> TelemetryClient {
    let mut c = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings(consent),
        BuildId(0xb1),
        SessionId(1),
    );
    let transport = HttpTransport::loopback(server.addr()).unwrap();
    c.set_uploader(Uploader::new(Box::new(transport), spool));
    c
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
}

fn start(c: &TelemetryClient, t: f64) {
    c.emit("session.start", t, &[("mode", Prop::Str("mission".into()))])
        .unwrap();
}

#[test]
fn consented_events_reach_ingest_in_batches() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let mut c = client(&server, Consent::Full, None);
    start(&c, 0.0);
    for i in 0..120 {
        // A 60 Hz frame with one 50 ms hitch: perf_hz 1 keeps two steady samples.
        let ms = if i == 30 { 50.0 } else { 16.0 };
        c.frame(i as f64 / 60.0, ms, 16.6, 4);
    }
    c.settings_applied(
        2.0,
        &SettingsApplied {
            preset: "high".into(),
            width: 1920,
            height: 1080,
            upscaler: "taau".into(),
            frame_cap: "refresh_minus_3".into(),
            hdr: false,
            device_kind: "keyboard_mouse".into(),
        },
    )
    .unwrap();
    let report = c.tick(2.0, ok);
    let upload = report.upload.unwrap();
    assert_eq!(upload.events_sent, 5, "start, 2 frames, 1 hitch, settings");
    assert_eq!(upload.refused, 0, "a correct client is never refused");
    let store = server.store();
    assert_eq!(store.events().len(), 5);
    assert_eq!((store.rejected, store.refused_consent), (0, 0));
    assert_eq!(store.region(LOCAL_REGION).defaulted, 1, "no region: home");
    let names: Vec<&str> = store
        .events()
        .iter()
        .map(|e| c.registry().schema(e.name).unwrap().name.as_str())
        .collect();
    assert!(names.contains(&"perf.hitch") && names.contains(&"settings.applied"));
    // Nothing more is due until the interval passes.
    assert!(c.tick(3.0, ok).upload.is_none());
}

#[test]
fn consent_off_puts_nothing_on_the_wire() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let mut c = client(&server, Consent::None, None);
    start(&c, 0.0);
    c.frame(0.0, 50.0, 16.0, 0);
    let _ = c.tick(100.0, ok);
    assert!(c.sink().is_empty());
    assert!(matches!(
        c.upload_crash_reports(&temp("none"), "gpu", &[]),
        Err(TelemetryError::NoConsent)
    ));
    // Crash-only consent: perf stays on the machine.
    let mut crashes = client(&server, Consent::Crashes, None);
    crashes.frame(0.0, 50.0, 16.0, 0);
    start(&crashes, 0.0);
    assert!(crashes.sink().is_empty());
    let _ = crashes.tick(100.0, ok);
    // Upload off overrides consent entirely.
    let mut off = client(&server, Consent::Full, None);
    off.apply_settings(TelemetrySettings {
        upload: false,
        ..settings(Consent::Full)
    });
    start(&off, 0.0);
    let _ = off.tick(100.0, ok);
    assert_eq!(server.store().requests, 0, "zero requests");
    assert_eq!(server.store().bytes, 0);
}

#[test]
fn an_outage_spools_batches_and_sends_them_first_later() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let dir = temp("spool");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut c = client(&server, Consent::Full, Some(spool.clone()));
    start(&c, 0.0);
    server.fail_next(1);
    let r = c.tick(0.0, ok).upload.unwrap();
    assert_eq!((r.events_sent, r.spooled), (0, 1));
    assert_eq!(spool.pending().len(), 1);
    // A later batch waits behind the spooled one.
    c.emit(
        "session.end",
        5.0,
        &[
            ("seconds", Prop::Float(5.0)),
            ("crashed", Prop::Bool(false)),
        ],
    )
    .unwrap();
    let r = c.tick(60.0, ok).upload.unwrap();
    assert_eq!((r.spool_sent, r.events_sent, r.refused), (1, 1, 0));
    assert!(spool.pending().is_empty());
    let store = server.store();
    assert_eq!(store.events().len(), 2);
    assert!(
        store.events()[0].time_s < store.events()[1].time_s,
        "oldest first"
    );
    // Lowering consent forgets spooled events.
    spool.push(SpoolKind::Events, b"{}").unwrap();
    c.apply_settings(settings(Consent::Crashes));
    let _ = c.tick(200.0, ok);
    assert!(spool.pending().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// TELE-21: a batch ingest refuses with 400 is dropped and counted, not spooled or resent, so it
/// cannot block the spool; an outage still spools.
#[test]
fn a_batch_ingest_refuses_is_dropped_not_spooled() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let dir = temp("rejected");
    let spool = Spool::open(&dir, 8).unwrap();
    let mut c = client(&server, Consent::Full, Some(spool.clone()));
    // A spooled batch that can never succeed, ahead of a good one.
    spool
        .push(SpoolKind::Events, b"this is not a batch")
        .unwrap();
    start(&c, 0.0);
    let r = c.tick(0.0, ok).upload.unwrap();
    assert_eq!(r.rejected, 1, "{r:?}");
    // After a refusal nothing more goes in that flush (TELE-22): the good batch is spooled.
    assert_eq!((r.spool_sent, r.events_sent, r.spooled), (0, 0, 1), "{r:?}");
    assert_eq!(spool.pending().len(), 1, "the refused batch left the spool");
    let r = c.tick(60.0, ok).upload.unwrap();
    assert_eq!((r.rejected, r.spool_sent), (0, 1), "{r:?}");
    assert!(spool.pending().is_empty());
    assert_eq!(server.store().events().len(), 1);
    // A transport failure still spools, and the spooled batch goes next time.
    server.fail_next(1);
    start(&c, 61.0);
    let r = c.tick(120.0, ok).upload.unwrap();
    assert_eq!((r.rejected, r.spooled), (0, 1), "{r:?}");
    let r = c.tick(180.0, ok).upload.unwrap();
    assert_eq!((r.rejected, r.spool_sent), (0, 1), "{r:?}");
    assert_eq!(server.store().events().len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// Answers 400 to every request while `refuse` is set, and passes requests to `inner` otherwise:
/// a proxy, or an ingest in the middle of a deploy, that wrongly refuses everything.
struct Refusing {
    inner: HttpTransport,
    refuse: Arc<std::sync::atomic::AtomicBool>,
}

impl Transport for Refusing {
    fn send(&mut self, request: &Request) -> Result<Response, TelemetryError> {
        if self.refuse.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(Response {
                status: 400,
                body: Vec::new(),
            });
        }
        self.inner.send(request)
    }
}

/// TELE-22: an ingest that wrongly answers 400 to everything costs at most one batch a flush.
/// The first refusal drops that batch and nothing more is sent; the spool and the new batch
/// wait, and go once ingest accepts again.
#[test]
fn a_wrong_400_does_not_drain_the_spool() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let dir = temp("wrong-400");
    let spool = Spool::open(&dir, 64).unwrap();
    for i in 0..10 {
        let batch = format!(
            r#"{{"events":[{{"name":"session.start","time_s":{i},"session":1,"build":"1","props":{{"mode":"mission"}}}}]}}"#
        );
        spool.push(SpoolKind::Events, batch.as_bytes()).unwrap();
    }
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut c = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings(Consent::Full),
        BuildId(0xb1),
        SessionId(1),
    );
    let transport = Refusing {
        inner: HttpTransport::loopback(server.addr()).unwrap(),
        refuse: refuse.clone(),
    };
    c.set_uploader(Uploader::new(Box::new(transport), Some(spool.clone())));
    start(&c, 0.0);
    // Three flushes against the refusing ingest: one batch dropped each, the rest kept.
    for (k, t) in [0.0, 60.0, 120.0].into_iter().enumerate() {
        let r = c.tick(t, ok).upload.unwrap();
        assert_eq!(
            (r.rejected, r.spool_sent, r.events_sent),
            (1, 0, 0),
            "{r:?}"
        );
        let spooled = if k == 0 { 1 } else { 0 };
        assert_eq!(r.spooled, spooled, "{r:?}");
        // 10 spooled and the new batch, less one a flush.
        assert_eq!(spool.pending().len(), 11 - (k + 1), "flush {k}");
    }
    assert!(server.store().events().is_empty());
    // Ingest accepts again: everything left goes.
    refuse.store(false, std::sync::atomic::Ordering::Relaxed);
    let r = c.tick(180.0, ok).upload.unwrap();
    assert_eq!((r.rejected, r.spool_sent), (0, 8), "{r:?}");
    assert!(spool.pending().is_empty());
    assert_eq!(server.store().events().len(), 8);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ingest_drops_unknown_and_personal_events() {
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let mut t = HttpTransport::loopback(server.addr()).unwrap();
    let body = br#"{"events":[
        {"name":"perf.typo","time_s":0,"session":1,"build":"1","props":{}},
        {"name":"session.start","time_s":0,"session":1,"build":"1","props":{"mode":"a@b.com"}},
        {"name":"session.start","time_s":0,"session":1,"build":"1","props":{"mode":"mission","email":"x"}},
        {"name":"session.start","time_s":0,"session":2,"build":"1","props":{"mode":"mission"}}
    ]}"#;
    let r = t
        .send(
            &Request::post(EVENTS_PATH, BATCH_CONTENT_TYPE, body.to_vec())
                .with_header(CONSENT_HEADER, "full"),
        )
        .unwrap();
    assert!(r.ok());
    let store = server.store();
    assert_eq!((store.events().len(), store.rejected), (1, 3));
    let bad = t.send(&Request::post(
        EVENTS_PATH,
        BATCH_CONTENT_TYPE,
        b"nope".to_vec(),
    ));
    assert_eq!(bad.unwrap().status, 400);
    assert!(HttpTransport::loopback("8.8.8.8:80".parse().unwrap()).is_err());
}

#[test]
fn diagnostics_crash_reports_upload_symbolicate_and_feed_the_crash_free_figure() {
    let module = euc_diagnostics::symbols::ModuleId::from_bytes(&[0xb1; 20]).unwrap();
    let row = |offset, name: &str| euc_diagnostics::symbols::SymbolRow {
        offset,
        size: 0x100,
        name: name.into(),
    };
    let mut symbols = SymbolIndex::new();
    symbols.add_table(euc_diagnostics::symbols::SymbolTable::new(
        module.clone(),
        vec![row(0x1000, "euc_kernel::step"), row(0x2000, "game::tick")],
    ));
    let server = IngestServer::start(Arc::new(EventRegistry::engine().unwrap()), symbols).unwrap();
    let dir = temp("crashes");
    // A report from build b1's session 3, written with diagnostics' own writer.
    let mut report = euc_diagnostics::CrashReport::new(
        euc_diagnostics::CrashKind::Panic,
        "stopped",
        vec!["0x7f0000002010".into(), "main".into()],
    );
    // The game was loaded at 0x7f0000000000; the upload must not say so.
    report.modules = vec![euc_diagnostics::CrashModule {
        name: "game".into(),
        id: module,
        base: 0x7f00_0000_0000,
        start: 0x1000,
        size: 0x2000,
    }];
    report.build_id = BuildId(0xb1).to_string();
    report.session = "3".into();
    report.write(&dir.join("3")).unwrap();
    std::fs::write(dir.join("notes.txt"), "not a report").unwrap();
    let found: Vec<CrashReport> = find_reports(&dir)
        .unwrap()
        .into_iter()
        .map(|(_, report)| report)
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].message, "stopped");
    assert_eq!(found[0].frames, ["0x7f0000002010", "main"]);
    assert_eq!(BuildId::parse(&found[0].build_id), Some(BuildId(0xb1)));

    let mut c = client(&server, Consent::Crashes, None);
    let crashes = c
        .upload_crash_reports(&dir, "Test GPU", &["euc.frame", "euc.tick"])
        .unwrap();
    assert_eq!(crashes.len(), 1);
    assert!(crashes[0].symbolicated);
    assert_eq!(
        crashes[0].frames[0], "game::tick+0x10",
        "top frame symbolicated"
    );
    assert_eq!(crashes[0].upload.frames, ["m0+0x2010", "main"]);
    assert_eq!(crashes[0].upload.gpu, "Test GPU");
    assert!(
        find_reports(&dir).unwrap().is_empty(),
        "sent reports are removed"
    );

    // Sessions 1 to 4 started; session 2 crashed (its end says so) and session 3's report
    // carried its id.
    let full = client(&server, Consent::Full, None);
    let registry = full.registry().clone();
    for s in 1..=4u64 {
        let e = registry
            .event(
                "session.start",
                0.0,
                SessionId(s),
                None,
                BuildId(0xb1),
                &[("mode", Prop::Str("m".into()))],
            )
            .unwrap();
        full.sink().emit(e);
    }
    let end = registry
        .event(
            "session.end",
            9.0,
            SessionId(2),
            None,
            BuildId(0xb1),
            &[("seconds", Prop::Float(9.0)), ("crashed", Prop::Bool(true))],
        )
        .unwrap();
    full.sink().emit(end);
    let mut full = full;
    full.tick(0.0, ok);
    let mut report = euc_diagnostics::CrashReport::new(
        euc_diagnostics::CrashKind::Signal(11),
        "boom",
        vec!["0x1004".into()],
    );
    report.build_id = BuildId(0xb1).to_string();
    report.session = "3".into();
    report.write(&dir.join("3")).unwrap();
    full.upload_crash_reports(&dir, "gpu", &[]).unwrap();
    let cf = server.crash_free();
    assert_eq!(
        cf,
        CrashFree {
            sessions: 4,
            crashed: 2
        }
    );
    assert_eq!(cf.percent(), Some(50.0));
    let playtest = CrashFree::from_reports(200, &found).percent().unwrap();
    assert!(
        (playtest - 99.5).abs() < 1e-9,
        "200 sessions, one report: {playtest}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn remote_config_is_fetched_cached_and_its_kill_switch_stops_upload() {
    let seed = [3u8; 32];
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let dir = temp("config");
    let mut c = client(&server, Consent::Full, None);
    c.set_config_cache(ConfigCache::new(
        public_key(&seed),
        Some(dir.join("config.ron")),
    ));
    let doc = RemoteConfig {
        generation: 1,
        crashes_without_consent: Vec::new(),
        entries: vec![ConfigEntry {
            cvar: "r.test_flag".into(),
            value: SettingValue::Bool(true),
            rollout_percent: 100,
            region: None,
            build_min: None,
            builds: Vec::new(),
        }],
    };
    server.set_config(SignedConfig::sign(&doc, &seed).unwrap().to_bytes().unwrap());
    let r = c.tick(0.0, ok);
    assert_eq!(r.config.unwrap().unwrap().kept, ["r.test_flag"]);
    assert_eq!(
        c.config_values(),
        vec![("r.test_flag".to_string(), SettingValue::Bool(true))]
    );
    // Not polled again before telemetry.config_poll_s.
    assert!(c.tick(30.0, ok).config.is_none());

    // A document signed with another key is ignored; the cached one stays.
    let forged = RemoteConfig {
        generation: 9,
        ..doc.clone()
    };
    server.set_config(
        SignedConfig::sign(&forged, &[4u8; 32])
            .unwrap()
            .to_bytes()
            .unwrap(),
    );
    let r = c.tick(61.0, ok);
    assert_eq!(r.config.unwrap(), Err(TelemetryError::BadSignature));
    assert_eq!(c.config_values().len(), 1);

    // The kill switch: telemetry.upload false forces nothing to be kept or sent.
    let kill = RemoteConfig {
        generation: 2,
        crashes_without_consent: Vec::new(),
        entries: vec![ConfigEntry {
            cvar: UPLOAD_KEY.into(),
            value: SettingValue::Bool(false),
            rollout_percent: 100,
            region: None,
            build_min: None,
            builds: Vec::new(),
        }],
    };
    server.set_config(
        SignedConfig::sign(&kill, &seed)
            .unwrap()
            .to_bytes()
            .unwrap(),
    );
    let before = server.store().events().len();
    let _ = c.tick(122.0, ok);
    assert_eq!(c.consent(), Consent::None);
    start(&c, 123.0);
    assert!(c.sink().is_empty());
    let _ = c.tick(300.0, ok);
    assert_eq!(server.store().events().len(), before);
    let _ = std::fs::remove_dir_all(dir);
}
