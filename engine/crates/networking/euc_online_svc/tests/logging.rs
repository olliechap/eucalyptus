//! The services' log (ONLN-18, #439 review F2, G1 to G3): `online-accounts`'s own subscriber,
//! captured over a buffer, carries the TLS and fleet warnings an operator needs, and no token,
//! TLS key line or join key.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::fake_api::{FakeApi, Reply};
use common::runtime;
use euc_online::join::{JoinKey, JOIN_KEY_ID};
use euc_online::{ImageDigest, RegionId, SessionHost, SessionId};
use euc_online_svc::fleet::{
    AgonesFleet, AllocationRequest, Fleet, FleetError, ServiceAccountFiles,
};
use euc_online_svc::tls::{self, Reloaded, TlsFiles};
use euc_tls::LocalCa;
use tracing_subscriber::fmt::MakeWriter;

const TOKEN: &str = "eyJhbGciOiJSUzI1NiJ9.logging-token.sig";

/// Everything the subscriber wrote.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("euc_logging_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_private(path: &std::path::Path, text: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn request() -> AllocationRequest {
    let host = SessionHost::new(
        0x4555_435f_4f4e_4c4e,
        euc_transport::Key::derive("fleet", b"connect token"),
        JoinKey::from_bytes(JOIN_KEY_ID, [0x5a; 32]),
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
        RegionId("local".into()),
        30,
        10,
    );
    AllocationRequest {
        session: SessionId(9),
        region: RegionId("eu-1".into()),
        join_key: host.session_join_key(SessionId(9)),
    }
}

/// The base64 lines of a PEM key: what a leaked key would show.
fn key_lines(pem: &str) -> Vec<String> {
    pem.lines()
        .filter(|l| !l.starts_with("-----") && l.len() >= 16)
        .map(str::to_string)
        .collect()
}

#[test]
fn the_services_log_holds_the_operator_lines_and_no_secret() {
    let captured = Captured::default();
    let subscriber = euc_online_svc::logging::subscriber(captured.clone());
    let ca = LocalCa::new("euc logging test CA").unwrap();
    let first = ca.issue(&["127.0.0.1"]).unwrap();
    let second = ca.issue(&["127.0.0.1"]).unwrap();
    let request = request();
    let join_key = request.join_key.annotation_hex();

    tracing::subscriber::with_default(subscriber, || {
        // A TLS load, an unreadable file, then a refused pair.
        let dir = Dir::new("tls");
        let files = TlsFiles {
            cert: dir.0.join("tls.crt"),
            key: dir.0.join("tls.key"),
        };
        write_private(&files.cert, &first.cert_pem);
        write_private(&files.key, &first.key_pem);
        let mut loaded = tls::load(&files).unwrap();
        std::fs::remove_file(&files.key).unwrap();
        assert_eq!(loaded.check(&files), Reloaded::Kept);
        // The second leaf's certificate with the first leaf's key: the pair does not match.
        write_private(&files.cert, &second.cert_pem);
        write_private(&files.key, &first.key_pem);
        assert_eq!(loaded.check(&files), Reloaded::Kept);

        // A fleet 401 with a token present, then a wrong CA whose file is gone by the reread.
        let rt = runtime();
        let sa = Dir::new("sa");
        let account = ServiceAccountFiles {
            token: sa.0.join("token"),
            ca: sa.0.join("ca.crt"),
        };
        std::fs::write(&account.token, format!("{TOKEN}\n")).unwrap();
        std::fs::write(&account.ca, &ca.cert_pem).unwrap();
        let api = FakeApi::start_tls(
            "127.0.0.1",
            vec![Reply::Json(401, format!(r#"{{"message":"{TOKEN}"}}"#))],
            &first,
        );
        let fleet = |files: &ServiceAccountFiles| {
            AgonesFleet::in_cluster(
                api.addr,
                files.clone(),
                "euc",
                "euc-fleet",
                ImageDigest([9; 32]),
                Duration::from_secs(2),
            )
            .unwrap()
        };
        let err = rt.block_on(fleet(&account).allocate(&request)).unwrap_err();
        assert_eq!(err, FleetError::Unauthorized);
        let other = LocalCa::new("euc another CA").unwrap();
        std::fs::write(&account.ca, &other.cert_pem).unwrap();
        let wrong = fleet(&account);
        std::fs::remove_file(&account.ca).unwrap();
        let err = rt.block_on(wrong.allocate(&request)).unwrap_err();
        assert_eq!(err, FleetError::Untrusted);
    });

    let log = captured.text();
    for line in log.lines() {
        println!("captured: {line}");
    }
    for fixed in [
        "tls certificate loaded",
        "the tls files could not be read; the old pair is kept",
        "the new tls pair was refused; the old pair is kept",
        "the fleet API's certificate was refused",
        "the cluster CA could not be reread; the old one is kept",
    ] {
        assert!(log.contains(fixed), "missing: {fixed}");
    }
    assert!(log.contains(" INFO ") && log.contains(" WARN "), "{log}");
    assert!(!log.contains('\u{1b}'), "ANSI escapes in the log");
    assert!(!log.contains(TOKEN), "the token is in the log");
    assert!(!log.contains("Bearer"), "a bearer value is in the log");
    assert!(!log.contains(&join_key), "the join key is in the log");
    for secret in key_lines(&first.key_pem)
        .into_iter()
        .chain(key_lines(&second.key_pem))
        .chain(key_lines(&ca.key_pem))
    {
        assert!(!log.contains(&secret), "a TLS key line is in the log");
    }
}

/// The filter is fixed: this crate at info, everything else only at warn.
#[test]
fn the_filter_keeps_this_crate_at_info_and_others_at_warn() {
    let captured = Captured::default();
    tracing::subscriber::with_default(
        euc_online_svc::logging::subscriber(captured.clone()),
        || {
            tracing::info!(target: "euc_online_svc::tls", "kept info");
            tracing::info!(target: "euc_online_svc::audit", "kept audit");
            tracing::info!(target: "h2::codec", "dropped info");
            tracing::debug!(target: "euc_online_svc::fleet", "dropped debug");
            tracing::warn!(target: "rustls::conn", "kept warn");
        },
    );
    let log = captured.text();
    assert!(log.contains("kept info") && log.contains("kept audit") && log.contains("kept warn"));
    assert!(!log.contains("dropped"), "{log}");
}
