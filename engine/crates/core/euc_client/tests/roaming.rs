//! SET-05: the profile roams through online services. Round trips through the in-process fake:
//! two machines meet through the account, machine rows never roam, a writer that went first is
//! merged with, and roaming off sends nothing.

#![cfg(feature = "online")]

use std::cell::RefCell;
use std::net::SocketAddr;
use std::rc::Rc;
use std::task::Poll;

use euc_client::{ProfileRoaming, RoamingError, RoamingSync};
use euc_online::{
    Call, CallId, CallPoll, FakeConfig, FakeOnline, Method, OnlineClient, OnlineError,
    OnlineTransport, PlatformToken,
};
use euc_reflect::settings::SettingValue;
use euc_settings::{PlayerSettings, PlayerSettingsDesc, SettingsStore, ROAMING_KEY};
use euc_transport::Key;

/// One fake service for every client of a test, as the account's machines share the service.
#[derive(Clone)]
struct Shared(Rc<RefCell<FakeOnline>>);

impl OnlineTransport for Shared {
    fn start(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: Vec<u8>,
        deadline: std::time::Instant,
    ) -> Result<CallId, OnlineError> {
        self.0.borrow_mut().start(method, auth, request, deadline)
    }
    fn poll(&mut self, call: CallId) -> CallPoll {
        self.0.borrow_mut().poll(call)
    }
    fn cancel(&mut self, call: CallId) {
        self.0.borrow_mut().cancel(call)
    }
}

fn service() -> Shared {
    let addr = SocketAddr::from(([127, 0, 0, 1], 40_000));
    let mut config = FakeConfig::new(0x4555_435f_524f_414d, Key::derive("roaming", b"k"), addr);
    config.now_s = 1_000;
    let fake = Rc::new(RefCell::new(FakeOnline::new(config)));
    fake.borrow_mut().set_latency_polls(1);
    Shared(fake)
}

fn wait<R>(online: &mut OnlineClient<Shared>, mut call: Call<R>) -> R {
    for _ in 0..100 {
        if let Poll::Ready(r) = online.poll(&mut call) {
            return r.unwrap();
        }
    }
    panic!("no reply");
}

/// A machine signed in to the player's account.
fn machine(service: &Shared, clock: u64) -> (OnlineClient<Shared>, PlayerSettings) {
    let mut online = OnlineClient::new(service.clone());
    let login = online
        .login(PlatformToken {
            platform: "dev".into(),
            token: b"player".to_vec(),
        })
        .unwrap();
    wait(&mut online, login);
    let mut settings = PlayerSettings::open(PlayerSettingsDesc::rows(&[]), None).0;
    settings.store.set_clock(Some(clock));
    (online, settings)
}

fn sync(
    online: &mut OnlineClient<Shared>,
    store: &mut SettingsStore,
) -> Result<RoamingSync, RoamingError> {
    let mut roaming = ProfileRoaming::new();
    roaming.start(online, store)?;
    for _ in 0..100 {
        if let Poll::Ready(r) = roaming.step(online, store) {
            assert!(!roaming.busy());
            return r;
        }
    }
    panic!("the sync did not finish");
}

fn stored(online: &mut OnlineClient<Shared>) -> String {
    let call = online.profile_bytes().unwrap();
    String::from_utf8(wait(online, call).data).unwrap()
}

#[test]
fn the_profile_roams_between_two_machines() {
    let service = service();
    let (mut home_online, mut home) = machine(&service, 100);
    home.store
        .set("ui.subtitles.size", SettingValue::Int(150))
        .unwrap();
    home.store
        .set("r.post.sharpen", SettingValue::Float(0.8))
        .unwrap();
    let first = sync(&mut home_online, &mut home.store).unwrap();
    assert_eq!(first.merged, None, "nothing was stored yet");
    assert!(!first.changed);
    assert!(first.wrote);
    assert_eq!((first.revision, first.tries), (1, 1));
    let doc = stored(&mut home_online);
    assert!(doc.contains("ui.subtitles.size"), "{doc}");
    assert!(
        !doc.contains("r.post.sharpen"),
        "machine rows never roam: {doc}"
    );

    // The second machine takes the profile and keeps its own machine rows.
    let (mut away_online, mut away) = machine(&service, 200);
    away.store
        .set("r.post.sharpen", SettingValue::Float(0.4))
        .unwrap();
    away.store
        .set("snd.music_db", SettingValue::Float(-20.0))
        .unwrap();
    let second = sync(&mut away_online, &mut away.store).unwrap();
    let merged = second.merged.as_ref().unwrap();
    assert!(
        merged.taken.contains(&"accessibility".to_string()),
        "{merged:?}"
    );
    assert!(second.wrote, "its newer audio goes up");
    assert!(second.changed, "the subtitles came down");
    assert_eq!(second.revision, 2);
    assert_eq!(
        away.store.get("ui.subtitles.size"),
        Some(SettingValue::Int(150))
    );
    assert_eq!(
        away.store.get("r.post.sharpen"),
        Some(SettingValue::Float(0.4))
    );

    // Back home: the audio change arrives, the machine row stays home's, and a sync with
    // nothing new writes nothing.
    let third = sync(&mut home_online, &mut home.store).unwrap();
    assert!(!third.wrote, "{third:?}");
    assert!(third.changed, "the audio came down");
    let fourth = sync(&mut home_online, &mut home.store).unwrap();
    assert!(!fourth.wrote && !fourth.changed, "{fourth:?}");
    assert_eq!(third.revision, 2);
    assert_eq!(
        home.store.get("snd.music_db"),
        Some(SettingValue::Float(-20.0))
    );
    assert_eq!(
        home.store.get("r.post.sharpen"),
        Some(SettingValue::Float(0.8))
    );
}

#[test]
fn a_machine_row_in_the_stored_document_is_ignored() {
    let service = service();
    let (mut online, mut s) = machine(&service, 100);
    let hostile = r#"(
        schema_version: 1,
        values: { "r.post.sharpen": 1.0, "ui.subtitles.speaker_names": false },
        stamps: { "accessibility": 999, "graphics": 999 },
    )"#;
    let put = online
        .put_profile_bytes(hostile.as_bytes().to_vec(), 0)
        .unwrap();
    wait(&mut online, put);
    let done = sync(&mut online, &mut s.store).unwrap();
    let merged = done.merged.unwrap();
    assert!(merged.rejected.contains(&"r.post.sharpen".to_string()));
    assert_eq!(
        s.store.get("r.post.sharpen"),
        Some(SettingValue::Float(0.2))
    );
    assert_eq!(
        s.store.get("ui.subtitles.speaker_names"),
        Some(SettingValue::Bool(false))
    );
    // The rewrite drops the machine row from the account too.
    assert!(done.wrote);
    assert!(!stored(&mut online).contains("r.post.sharpen"));
}

#[test]
fn a_writer_that_went_first_is_merged_with() {
    let service = service();
    let (mut a_online, mut a) = machine(&service, 300);
    let (mut b_online, mut b) = machine(&service, 100);
    b.store
        .set("ui.subtitles.size", SettingValue::Int(150))
        .unwrap();
    a.store
        .set("snd.music_db", SettingValue::Float(-12.0))
        .unwrap();

    // A reads; B writes before A's write lands.
    let mut roaming = ProfileRoaming::new();
    roaming.start(&mut a_online, &a.store).unwrap();
    sync(&mut b_online, &mut b.store).unwrap();
    let done = loop {
        if let Poll::Ready(r) = roaming.step(&mut a_online, &mut a.store) {
            break r.unwrap();
        }
    };
    assert_eq!(done.tries, 2, "{done:?}");
    assert!(done.wrote);
    assert_eq!(done.revision, 2);
    let doc = stored(&mut a_online);
    assert!(doc.contains("ui.subtitles.size"), "B's change kept: {doc}");
    assert!(doc.contains("snd.music_db"), "A's change kept: {doc}");
}

#[test]
fn roaming_off_reads_and_writes_nothing() {
    let service = service();
    let (mut online, mut s) = machine(&service, 100);
    s.store.set(ROAMING_KEY, SettingValue::Bool(false)).unwrap();
    let calls = service.0.borrow().log().len();
    assert!(matches!(
        sync(&mut online, &mut s.store),
        Err(RoamingError::Off)
    ));
    assert_eq!(service.0.borrow().log().len(), calls);
}

/// TELE-17: every online failure a sync meets reaches telemetry as `online.error`, by the call
/// that failed and its codes, never the message.
mod reported {
    use super::*;
    use euc_online::StatusCode;
    use euc_telemetry::{
        BuildId, Consent, EventRegistry, Prop, SessionId, TelemetryClient, TelemetrySettings,
    };
    use std::collections::BTreeSet;

    const SECRET: &str = "profile of player 203.0.113.9 is locked";

    /// The shared fake, except that every profile write fails as `unavailable`.
    #[derive(Clone)]
    struct FailingWrites {
        inner: Shared,
        writes: Rc<RefCell<BTreeSet<CallId>>>,
    }

    impl OnlineTransport for FailingWrites {
        fn start(
            &mut self,
            method: Method,
            auth: Option<&[u8]>,
            request: Vec<u8>,
            deadline: std::time::Instant,
        ) -> Result<CallId, OnlineError> {
            let id = self.inner.start(method, auth, request, deadline)?;
            if method == Method::PutProfileBytes {
                self.writes.borrow_mut().insert(id);
            }
            Ok(id)
        }
        fn poll(&mut self, call: CallId) -> CallPoll {
            if self.writes.borrow_mut().remove(&call) {
                self.inner.cancel(call);
                return CallPoll::Ready(Err(OnlineError::Status {
                    code: StatusCode::Unavailable,
                    message: SECRET.into(),
                }));
            }
            self.inner.poll(call)
        }
        fn cancel(&mut self, call: CallId) {
            self.writes.borrow_mut().remove(&call);
            self.inner.cancel(call)
        }
    }

    fn telemetry() -> TelemetryClient {
        TelemetryClient::new(
            EventRegistry::engine().unwrap(),
            TelemetrySettings {
                consent: Consent::Full,
                upload: true,
                ..TelemetrySettings::default()
            },
            BuildId(1),
            SessionId(1),
        )
    }

    /// The `online.error` events `telemetry` kept, as their text props.
    fn errors(telemetry: &TelemetryClient) -> Vec<Vec<String>> {
        telemetry
            .sink()
            .drain(usize::MAX)
            .into_iter()
            .map(|event| {
                event
                    .props
                    .iter()
                    .map(|p| match p {
                        Prop::Str(s) => s.clone(),
                        other => panic!("{other:?} in online.error"),
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_failed_write_is_reported_as_online_error() {
        let service = service();
        let (_, mut settings) = machine(&service, 100);
        let transport = FailingWrites {
            inner: service.clone(),
            writes: Rc::default(),
        };
        let mut online = OnlineClient::new(transport);
        let mut login = online
            .login(PlatformToken {
                platform: "dev".into(),
                token: b"player".to_vec(),
            })
            .unwrap();
        for _ in 0..100 {
            if let Poll::Ready(r) = online.poll(&mut login) {
                r.unwrap();
                break;
            }
        }
        let telemetry = telemetry();
        let mut roaming = ProfileRoaming::new();
        roaming.start(&mut online, &settings.store).unwrap();
        let mut result = None;
        for _ in 0..100 {
            if let Poll::Ready(r) =
                roaming.step_reported(&mut online, &mut settings.store, &telemetry, 1.0)
            {
                result = Some(r);
                break;
            }
        }
        assert!(matches!(result, Some(Err(RoamingError::Online(_)))));
        assert_eq!(
            errors(&telemetry),
            [["accounts", "put_profile_bytes", "status", "unavailable"]]
        );
    }

    #[test]
    fn a_start_that_fails_is_reported_and_roaming_off_is_not() {
        let service = service();
        let mut online = OnlineClient::new(service.clone());
        let settings = PlayerSettings::open(PlayerSettingsDesc::rows(&[]), None).0;
        let telemetry = telemetry();
        let mut roaming = ProfileRoaming::new();
        // Not logged in: the read cannot start.
        let error = roaming.start(&mut online, &settings.store).unwrap_err();
        assert!(matches!(
            error,
            RoamingError::Online(OnlineError::NotLoggedIn)
        ));
        assert_eq!(roaming.report_error(&telemetry, 1.0, &error), Ok(true));
        assert_eq!(
            roaming.report_error(&telemetry, 1.0, &RoamingError::Off),
            Ok(false)
        );
        assert_eq!(
            errors(&telemetry),
            [["accounts", "get_profile_bytes", "not_logged_in", "none"]]
        );
    }
}
