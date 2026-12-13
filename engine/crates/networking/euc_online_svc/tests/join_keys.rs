//! Session keys (ONLN-04): the master join key, every key derived from it and the connect-token
//! key never leave the service, dev keys exist only with `tools` on loopback, and the services
//! refuse a per-server mint limit that could fill a server's used-token cache. Rules:
//! reviews/onln04-expansion-review.md, Q4, Q5, R2, R4 and R9.
#![cfg(feature = "tools")]
#![allow(clippy::disallowed_methods)]

mod common;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use common::{as_caller, runtime, START_MS};
use euc_online::dev::{sign_in_token, DevKey};
use euc_online::join::JOIN_KEY_ID;
use euc_online::{wire, AccountId, RegionId, SessionId};
use euc_online_svc::sessions::{DEV_JOIN_KEY_FILE, DEV_TOKEN_KEY_FILE};
use euc_online_svc::wire::accounts_server::Accounts;
use euc_online_svc::wire::parties_server::Parties;
use euc_online_svc::wire::sessions_server::Sessions;
use euc_online_svc::{
    load_session_keys, session_host, AccountsService, Clock, DevAuth, KeyArgs, ManualClock,
    MemoryStore, Platforms, SessionConfig, SessionsService, SocialService,
};
use prost::Message;
use tonic::Request;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_svc_keys_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_key(path: &Path, bytes: &[u8; 32]) {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).unwrap().write_all(bytes).unwrap();
}

fn random_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    getrandom::fill(&mut k).unwrap();
    k
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `haystack` holds any 8 bytes in a row of `secret`: raw, as hex in either case, or as
/// a Rust `Debug` list.
fn holds(haystack: &[u8], secret: &[u8; 32]) -> bool {
    let text = String::from_utf8_lossy(haystack).to_lowercase();
    secret.windows(8).any(|w| {
        haystack.windows(8).any(|x| x == w)
            || text.contains(&hex(w))
            || text.contains(
                &w.iter()
                    .map(|b| b.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
    })
}

/// Records every tracing event and span field, as a log would hold them.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<String>>);

struct Fields(Arc<Mutex<String>>);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0.lock().unwrap(), "{}={:?} ", field.name(), value);
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        span.record(&mut Fields(self.0.clone()));
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        values.record(&mut Fields(self.0.clone()));
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = self.0.lock().unwrap();
        let _ = write!(text, "{} ", event.metadata().target());
        drop(text);
        event.record(&mut Fields(self.0.clone()));
        self.0.lock().unwrap().push('\n');
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Runs the binary with `args` until it prints its listening line or exits, then stops it.
/// Returns its exit success, stdout and stderr.
fn run_binary(args: &[&str]) -> (Option<bool>, Vec<u8>, Vec<u8>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_online-accounts"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut err = Vec::new();
    let mut line = String::new();
    let mut started = false;
    loop {
        line.clear();
        if stderr.read_line(&mut line).unwrap() == 0 {
            break;
        }
        err.extend_from_slice(line.as_bytes());
        if line.contains("listening on") {
            started = true;
            let _ = child.kill();
            break;
        }
    }
    let status = child.wait().unwrap();
    let exited = (!started).then(|| status.success());
    let _ = stderr.read_to_end(&mut err);
    let mut out = Vec::new();
    let _ = child.stdout.take().unwrap().read_to_end(&mut out);
    (exited, out, err)
}

#[test]
fn the_master_join_key_never_leaves_the_service() {
    let dir = temp("leak");
    let (token_bytes, join_bytes) = (random_key(), random_key());
    let token_file = dir.join("token.key");
    let join_file = dir.join("join.key");
    write_key(&token_file, &token_bytes);
    write_key(&join_file, &join_bytes);
    let args = KeyArgs {
        token_key_file: Some(token_file.clone()),
        join_key_file: Some(join_file.clone()),
    };
    let loopback = [SocketAddr::from(([127, 0, 0, 1], 0))];
    let keys = load_session_keys(&args, &loopback, || unreachable!()).unwrap();
    let config = SessionConfig::default();
    let host = session_host(
        7,
        &keys,
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
        RegionId("local".into()),
        &config,
    );
    let mut printed = format!("{keys:?} {host:?} {config:?}");

    let dev_key = DevKey::generate().unwrap();
    // Sessions run on a fleet behind a fake Kubernetes API, whose requests are checked too
    // (ONLN-05, R1.2).
    let api = common::fake_api::FakeApi::start(vec![
        common::fake_api::allocated("gs-leak", "127.0.0.1", 41_000),
        common::fake_api::Reply::Json(200, "{}".into()),
    ]);
    let fleet = euc_online_svc::fleet::AgonesFleet::new(
        &api.base(),
        "euc",
        "euc-fleet",
        euc_online::ImageDigest([0; 32]),
        std::time::Duration::from_secs(2),
    )
    .unwrap();
    let store = Arc::new(
        MemoryStore::new()
            .with_sessions(host, config.mint)
            .with_fleet(Arc::new(fleet)),
    );
    let clock = ManualClock::at_ms(START_MS);
    let platforms = Platforms::new().with(Arc::new(DevAuth::new(dev_key.clone())));
    let accounts = AccountsService::new(store.clone(), Arc::new(clock.clone()), platforms);
    let parties = SocialService::new(store.clone(), Arc::new(clock.clone()));
    let sessions = SessionsService::new(store.clone(), Arc::new(clock.clone()));

    let capture = Capture::default();
    let mut replies: Vec<Vec<u8>> = Vec::new();
    let mut session_ids = Vec::new();
    tracing::subscriber::with_default(capture.clone(), || {
        runtime().block_on(async {
            let mut record = |m: &dyn Fn() -> (Vec<u8>, String)| {
                let (bytes, debug) = m();
                replies.push(bytes);
                printed.push_str(&debug);
            };
            let login = accounts
                .login(Request::new(wire::LoginRequest {
                    platform: "dev".into(),
                    token: sign_in_token(&dev_key, "leak-lead", clock.now_s() + 60).unwrap(),
                }))
                .await
                .unwrap()
                .into_inner();
            let account = AccountId(
                euc_online::id128_from_wire(&login.profile.as_ref().unwrap().account, "a").unwrap(),
            );
            parties
                .create_party(as_caller(account, wire::CreatePartyRequest {}))
                .await
                .unwrap();
            let created = sessions
                .create_private_session(as_caller(
                    account,
                    wire::CreatePrivateSessionRequest {
                        mode: 1,
                        region: String::new(),
                    },
                ))
                .await
                .unwrap()
                .into_inner();
            record(&|| (created.encode_to_vec(), format!("{created:?}")));
            let id = created.session.as_ref().unwrap().id.clone();
            session_ids.push(SessionId(euc_online::id128_from_wire(&id, "s").unwrap()));
            for _ in 0..3 {
                let joined = sessions
                    .join_session(as_caller(
                        account,
                        wire::JoinSessionRequest {
                            session: id.clone(),
                            ..Default::default()
                        },
                    ))
                    .await
                    .unwrap()
                    .into_inner();
                record(&|| (joined.encode_to_vec(), format!("{joined:?}")));
            }
            let refused = sessions
                .join_session(as_caller(
                    account,
                    wire::JoinSessionRequest {
                        session: vec![9; 16],
                        ..Default::default()
                    },
                ))
                .await
                .unwrap_err();
            record(&|| {
                (
                    refused.message().as_bytes().to_vec(),
                    format!("{refused:?}"),
                )
            });
            let got = sessions
                .get_session(as_caller(account, wire::GetSessionRequest {}))
                .await
                .unwrap()
                .into_inner();
            record(&|| (got.encode_to_vec(), format!("{got:?}")));
            let export = accounts
                .export_account(as_caller(account, wire::ExportAccountRequest {}))
                .await
                .unwrap()
                .into_inner();
            assert!(export.session.is_some());
            record(&|| (export.encode_to_vec(), format!("{export:?}")));
            sessions
                .end_session(as_caller(account, wire::EndSessionRequest {}))
                .await
                .unwrap();
            // The release runs on its own task: wait until the API has had it. The deadline
            // only guards a hang.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while api.received().len() < 2 {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the release never reached the API"
                );
                tokio::task::yield_now().await;
            }
            accounts
                .delete_account(as_caller(
                    account,
                    wire::DeleteAccountRequest {
                        confirm_account: euc_online::id128_to_wire(account.0),
                    },
                ))
                .await
                .unwrap();
        });
    });
    let log = capture.0.lock().unwrap().clone();
    assert!(
        log.contains("op=\"export\"") && log.contains("op=\"delete\""),
        "{log}"
    );

    let (exited, out, err) = run_binary(&[
        "--listen",
        "127.0.0.1:0",
        "--health",
        "127.0.0.1:0",
        "--token-key-file",
        token_file.to_str().unwrap(),
        "--join-key-file",
        join_file.to_str().unwrap(),
    ]);
    assert_eq!(
        exited,
        None,
        "it started: {}",
        String::from_utf8_lossy(&err)
    );

    // The master, every key derived from it (R1, computed here from the review's text) and the
    // connect-token key.
    let mut secrets = vec![
        ("connect-token key", token_bytes),
        ("master join key", join_bytes),
    ];
    for s in &session_ids {
        let mut material = join_bytes.to_vec();
        material.push(JOIN_KEY_ID);
        material.extend_from_slice(&s.0.to_le_bytes());
        secrets.push((
            "a session key",
            blake3::derive_key("eucalyptus online join v1", &material),
        ));
    }
    assert_eq!(replies.len(), 7);
    // The fleet API got the allocation, with the session's own key, and the release; never the
    // master join key or the connect-token key.
    let requests = api.received();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(
        holds(&requests[0].body, &secrets[2].1),
        "the session key is handed over"
    );
    for (what, secret) in &secrets[..2] {
        for request in &requests {
            assert!(!holds(&request.body, secret), "{what} in a fleet request");
            assert!(!holds(request.line.as_bytes(), secret), "{what} in a path");
        }
    }
    for (what, secret) in &secrets {
        for (i, reply) in replies.iter().enumerate() {
            assert!(!holds(reply, secret), "{what} in reply {i}");
        }
        assert!(!holds(log.as_bytes(), secret), "{what} in the log");
        assert!(!holds(printed.as_bytes(), secret), "{what} in Debug output");
        assert!(!holds(&out, secret), "{what} on stdout");
        assert!(!holds(&err, secret), "{what} on stderr");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_service_refuses_a_server_limit_that_could_fill_the_cache() {
    let config = SessionConfig::from_settings(|k| match k {
        "net.token_expiry_s" => Some(300),
        "online.mint_per_server_s" => Some(200),
        _ => None,
    });
    let err = config.check().unwrap_err();
    assert!(err.contains("60400") && err.contains("32768"), "{err}");
    assert!(SessionConfig::default().check().is_ok());
    // The binary refuses to start, before it reads any key.
    let (exited, _, err) = run_binary(&[
        "--listen",
        "127.0.0.1:0",
        "--health",
        "127.0.0.1:0",
        "--token-expiry-s",
        "300",
    ]);
    assert_eq!(exited, Some(false));
    let err = String::from_utf8_lossy(&err);
    assert!(err.contains("32768"), "{err}");
}

#[test]
fn dev_keys_need_tools_and_loopback() {
    let dir = temp("dev");
    let open = [SocketAddr::from(([0, 0, 0, 0], 50051))];
    let err = load_session_keys(&KeyArgs::default(), &open, || Ok(dir.clone())).unwrap_err();
    assert!(err.contains("loopback"), "{err}");
    assert!(!dir.join(DEV_JOIN_KEY_FILE).exists(), "nothing written");
    // On loopback, dev key files are made in the given per-user directory, private, and read
    // again on the next start.
    let loopback = [
        SocketAddr::from(([127, 0, 0, 1], 50051)),
        SocketAddr::from(([127, 0, 0, 1], 50052)),
    ];
    let first = load_session_keys(&KeyArgs::default(), &loopback, || Ok(dir.clone())).unwrap();
    assert_eq!(
        first.dev_files,
        [dir.join(DEV_TOKEN_KEY_FILE), dir.join(DEV_JOIN_KEY_FILE)]
    );
    #[cfg(unix)]
    for f in &first.dev_files {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(f).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let again = load_session_keys(&KeyArgs::default(), &loopback, || Ok(dir.clone())).unwrap();
    assert_eq!(first.token_key.0, again.token_key.0);
    // One key file without the other is refused.
    let half = KeyArgs {
        token_key_file: Some(dir.join(DEV_TOKEN_KEY_FILE)),
        join_key_file: None,
    };
    assert!(load_session_keys(&half, &loopback, || Ok(dir.clone())).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// `--fleet agones` (ONLN-05, R2): a loopback API only, on a build listening only on loopback,
/// with an image digest; a good set starts.
#[test]
fn the_agones_fleet_flags_are_checked() {
    let dir = temp("fleet_flags");
    let (token_file, join_file) = (dir.join("token.key"), dir.join("join.key"));
    write_key(&token_file, &random_key());
    write_key(&join_file, &random_key());
    let image = "ab".repeat(32);
    let run = |listen: &str, api: &str, image: &str| {
        run_binary(&[
            "--listen",
            listen,
            "--health",
            "127.0.0.1:0",
            "--token-key-file",
            token_file.to_str().unwrap(),
            "--join-key-file",
            join_file.to_str().unwrap(),
            "--fleet",
            "agones",
            "--fleet-api",
            api,
            "--fleet-name",
            "euc-fleet",
            "--fleet-image",
            image,
        ])
    };
    let refused = |(exited, _, err): (Option<bool>, Vec<u8>, Vec<u8>), text: &str| {
        let err = String::from_utf8_lossy(&err).to_string();
        assert_eq!(exited, Some(false), "{err}");
        assert!(err.contains(text), "{err}");
    };
    refused(
        run("0.0.0.0:0", "http://127.0.0.1:8001", &image),
        "listens only on loopback",
    );
    refused(
        run("127.0.0.1:0", "http://10.0.0.1:8001", &image),
        "--fleet-api: the fleet API must be http:// to a loopback address",
    );
    refused(
        run("127.0.0.1:0", "https://127.0.0.1:8001", &image),
        "loopback",
    );
    refused(
        run("127.0.0.1:0", "http://127.0.0.1:8001", "AB"),
        "--fleet-image is 64 lowercase hex characters",
    );
    let (exited, _, err) = run("127.0.0.1:0", "http://127.0.0.1:8001", &image);
    assert_eq!(exited, None, "{}", String::from_utf8_lossy(&err));
    let _ = std::fs::remove_dir_all(dir);
}
