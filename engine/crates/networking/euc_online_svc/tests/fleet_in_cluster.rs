//! ONLN-18 leg B: `AgonesFleet::in_cluster` against a fake Kubernetes API over TLS
//! (reviews/onln18-plan-review.md, C11, C12 and C19). The API's certificate is issued by a local
//! CA for the address dialled; the services trust only that CA and sign in with the projected
//! token, reread before every call.
#![allow(clippy::disallowed_methods)]

mod common;

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use common::fake_api::{allocated, FakeApi, Reply};
use common::runtime;
use euc_online::join::{JoinKey, JOIN_KEY_ID};
use euc_online::{ImageDigest, RegionId, SessionHost, SessionId};
use euc_online_svc::fleet::{
    check_fleet_api, in_cluster_address, AgonesFleet, AllocationRequest, Fleet, FleetApiHealth,
    FleetApiStatus, FleetError, FleetServer, ServiceAccountFiles, FLEET_SELF_CHECK_NAME,
};
use euc_tls::LocalCa;

const IMAGE: ImageDigest = ImageDigest([9; 32]);
const TOKEN: &str = "eyJhbGciOiJSUzI1NiJ9.first-token.sig";
const ROTATED: &str = "eyJhbGciOiJSUzI1NiJ9.rotated-token.sig";

fn request(session: u128) -> AllocationRequest {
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
        session: SessionId(session),
        region: RegionId("eu-1".into()),
        join_key: host.session_join_key(SessionId(session)),
    }
}

/// A projected volume in a temporary folder: `token` and `ca.crt`.
struct Volume {
    dir: tempdir::Dir,
    files: ServiceAccountFiles,
}

mod tempdir {
    pub struct Dir(pub std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

impl Volume {
    fn new(ca: &LocalCa, token: Option<&str>) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("euc_sa_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let files = ServiceAccountFiles {
            token: path.join("token"),
            ca: path.join("ca.crt"),
        };
        std::fs::write(&files.ca, &ca.cert_pem).unwrap();
        if let Some(token) = token {
            std::fs::write(&files.token, format!("{token}\n")).unwrap();
        }
        Self {
            dir: tempdir::Dir(path),
            files,
        }
    }

    fn token(&self, token: &[u8]) {
        std::fs::write(&self.files.token, token).unwrap();
    }

    fn path(&self) -> &Path {
        &self.dir.0
    }
}

fn fleet(api: &FakeApi, volume: &Volume) -> AgonesFleet {
    AgonesFleet::in_cluster(
        api.addr,
        volume.files.clone(),
        "euc",
        "euc-fleet",
        IMAGE,
        Duration::from_secs(2),
    )
    .unwrap()
}

fn server() -> FleetServer {
    FleetServer {
        name: "euc-fleet-x7k2p".into(),
        endpoint: "172.18.0.2:7654".parse().unwrap(),
        image: IMAGE,
        web_gateway: None,
    }
}

/// C12: the token is sent as a bearer token, and a rotated token is read for the next call.
#[test]
fn the_bearer_token_is_sent_and_reread_after_a_rotation() {
    let ca = LocalCa::new("euc test cluster CA").unwrap();
    let leaf = ca.issue(&["127.0.0.1"]).unwrap();
    let api = FakeApi::start_tls(
        "127.0.0.1",
        vec![
            allocated("euc-fleet-x7k2p", "172.18.0.2", 7654),
            Reply::Json(200, "{}".into()),
        ],
        &leaf,
    );
    let volume = Volume::new(&ca, Some(TOKEN));
    let fleet = fleet(&api, &volume);
    let rt = runtime();
    let got = rt.block_on(fleet.allocate(&request(7))).unwrap();
    assert_eq!(got.name, "euc-fleet-x7k2p");
    volume.token(ROTATED.as_bytes());
    rt.block_on(fleet.release(&server())).unwrap();
    let seen = api.received();
    assert_eq!(seen.len(), 2);
    assert!(seen[0]
        .head
        .contains(&format!("authorization: Bearer {TOKEN}\r\n")));
    assert!(seen[1]
        .head
        .contains(&format!("authorization: Bearer {ROTATED}\r\n")));
    assert!(seen[1]
        .line
        .starts_with("DELETE /apis/agones.dev/v1/namespaces/euc/gameservers/euc-fleet-x7k2p "));
    assert!(seen[0].head.contains(&format!("host: {}\r\n", api.addr)));
    // Nothing prints the token.
    let shown = format!("{fleet:?}");
    assert!(
        !shown.contains(TOKEN) && !shown.contains(ROTATED),
        "{shown}"
    );
}

/// C12: a missing or malformed token, a 401 and a 403 are each `Unauthorized`, with no token
/// in the text; a bad token sends nothing.
#[test]
fn a_missing_bad_expired_or_refused_token_is_unauthorized() {
    let ca = LocalCa::new("euc test cluster CA").unwrap();
    let leaf = ca.issue(&["127.0.0.1"]).unwrap();
    let rt = runtime();

    let api = FakeApi::start_tls("127.0.0.1", vec![], &leaf);
    let volume = Volume::new(&ca, None);
    let fleet = fleet(&api, &volume);
    let err = rt.block_on(fleet.allocate(&request(1))).unwrap_err();
    assert_eq!(err, FleetError::Unauthorized, "a missing token");
    for bad in [
        b"".to_vec(),
        b"\n".to_vec(),
        b"two words".to_vec(),
        b"tab\tinside".to_vec(),
        b"two\n\n".to_vec(),
        "non-ascii-\u{e9}".as_bytes().to_vec(),
        vec![b'a'; 16 * 1024 + 1],
    ] {
        volume.token(&bad);
        let err = rt.block_on(fleet.allocate(&request(1))).unwrap_err();
        assert_eq!(
            err,
            FleetError::Unauthorized,
            "{:?}",
            &bad[..bad.len().min(12)]
        );
    }
    assert!(api.received().is_empty(), "a bad token sent a request");
    // The largest token allowed is sent.
    volume.token(&vec![b'a'; 16 * 1024]);
    let _ = rt.block_on(fleet.allocate(&request(1)));
    assert_eq!(api.received().len(), 1);

    for status in [401, 403] {
        let api = FakeApi::start_tls(
            "127.0.0.1",
            vec![Reply::Json(status, format!(r#"{{"message":"{TOKEN}"}}"#))],
            &leaf,
        );
        let volume = Volume::new(&ca, Some(TOKEN));
        let err = rt
            .block_on(fleet_for(&api, &volume).allocate(&request(2)))
            .unwrap_err();
        assert_eq!(err, FleetError::Unauthorized, "{status}");
        assert!(!err.to_string().contains(TOKEN));
        assert!(!format!("{err:?}").contains(TOKEN));
    }
}

fn fleet_for(api: &FakeApi, volume: &Volume) -> AgonesFleet {
    fleet(api, volume)
}

/// C11 and C12: a CA that did not issue the API's certificate fails at connect and sends no
/// token; the CA is reread after that failure, so a rotated CA is used by the next call.
#[test]
fn a_wrong_ca_fails_and_a_rotated_ca_is_reread() {
    let ca = LocalCa::new("euc test cluster CA").unwrap();
    let other = LocalCa::new("euc test cluster CA").unwrap();
    let leaf = ca.issue(&["127.0.0.1"]).unwrap();
    let api = FakeApi::start_tls(
        "127.0.0.1",
        vec![allocated("euc-fleet-x7k2p", "172.18.0.2", 7654)],
        &leaf,
    );
    let volume = Volume::new(&other, Some(TOKEN));
    let fleet = fleet(&api, &volume);
    let rt = runtime();
    let err = rt.block_on(fleet.allocate(&request(3))).unwrap_err();
    assert_eq!(err, FleetError::Untrusted);
    assert!(
        api.received().is_empty(),
        "the token went to an untrusted server"
    );
    // kubelet updates ca.crt; the client still holds the old CA, so the next call fails, rereads
    // the file, and the call after it uses the new CA.
    std::fs::write(&volume.files.ca, &ca.cert_pem).unwrap();
    let err = rt.block_on(fleet.allocate(&request(3))).unwrap_err();
    assert_eq!(err, FleetError::Untrusted);
    assert!(api.received().is_empty());
    rt.block_on(fleet.allocate(&request(3))).unwrap();
    assert_eq!(api.received().len(), 1);
    assert!(volume.path().exists());
}

/// C11: the certificate must carry the dialled IP as an IP SAN; a name SAN or another IP
/// fails, and no token is sent.
#[test]
fn an_ip_san_mismatch_fails() {
    let ca = LocalCa::new("euc test cluster CA").unwrap();
    let rt = runtime();
    for names in [&["10.96.0.1"][..], &["kubernetes.default.svc"][..]] {
        let leaf = ca.issue(names).unwrap();
        let api = FakeApi::start_tls(
            "127.0.0.1",
            vec![allocated("euc-fleet-x7k2p", "172.18.0.2", 7654)],
            &leaf,
        );
        let volume = Volume::new(&ca, Some(TOKEN));
        let err = rt
            .block_on(fleet(&api, &volume).allocate(&request(4)))
            .unwrap_err();
        assert_eq!(err, FleetError::Untrusted, "{names:?}");
        assert!(api.received().is_empty(), "{names:?}");
    }
}

/// C11: the address is an IP literal and a port; a name, a zone, no port or port 0 is refused,
/// and nothing is looked up. A CA that does not read is refused at start.
#[test]
fn the_api_address_is_an_ip_literal_and_the_ca_must_read() {
    assert_eq!(
        in_cluster_address(Some("10.96.0.1"), Some("443")),
        Ok("10.96.0.1:443".parse().unwrap())
    );
    assert_eq!(
        in_cluster_address(Some("fd00:10:96::1"), Some("6443")),
        Ok("[fd00:10:96::1]:6443".parse().unwrap())
    );
    for (host, port) in [
        (Some("kubernetes.default.svc"), Some("443")),
        (Some("localhost"), Some("443")),
        (Some("fe80::1%eth0"), Some("443")),
        (Some("[::1]"), Some("443")),
        (Some("10.96.0.1"), Some("0")),
        (Some("10.96.0.1"), Some("https")),
        (Some("10.96.0.1"), None),
        (None, Some("443")),
        (Some(""), Some("443")),
    ] {
        assert_eq!(
            in_cluster_address(host, port),
            Err(FleetError::NotInCluster),
            "{host:?} {port:?}"
        );
    }
    let ca = LocalCa::new("euc test cluster CA").unwrap();
    let volume = Volume::new(&ca, Some(TOKEN));
    std::fs::write(&volume.files.ca, "not a certificate").unwrap();
    let err = AgonesFleet::in_cluster(
        "10.96.0.1:443".parse().unwrap(),
        volume.files.clone(),
        "euc",
        "euc-fleet",
        IMAGE,
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert_eq!(err, FleetError::BadCa);
    std::fs::remove_file(&volume.files.ca).unwrap();
    let missing = AgonesFleet::in_cluster(
        "10.96.0.1:443".parse().unwrap(),
        volume.files.clone(),
        "euc",
        "euc-fleet",
        IMAGE,
        Duration::from_secs(1),
    );
    assert_eq!(missing.unwrap_err(), FleetError::BadCa);
}

/// D1: the start-up self-check against the fake API over TLS, one test per outcome. 404 and 200
/// are ready; 401, 403, a wrong CA and a missing token stop the service; a refused connection
/// and a 503 serve on and retry until the API answers.
#[test]
fn the_self_check_reads_every_outcome() {
    let ca = LocalCa::new("euc test cluster CA").unwrap();
    let other = LocalCa::new("euc test cluster CA").unwrap();
    let leaf = ca.issue(&["127.0.0.1"]).unwrap();
    let rt = runtime();
    let check = |api: &FakeApi, volume: &Volume| {
        let health = FleetApiHealth::default();
        let fleet = std::sync::Arc::new(fleet(api, volume));
        let got = rt.block_on(check_fleet_api(
            fleet,
            health.clone(),
            Duration::from_millis(50),
            |_: &str| {},
        ));
        (got, health)
    };

    for status in [404, 200] {
        let api = FakeApi::start_tls("127.0.0.1", vec![Reply::Json(status, "{}".into())], &leaf);
        let volume = Volume::new(&ca, Some(TOKEN));
        let (got, health) = check(&api, &volume);
        assert_eq!(got, Ok(()), "{status}");
        assert_eq!(health.get(), FleetApiStatus::Ok);
        let seen = api.received();
        assert_eq!(
            seen[0].line,
            format!("GET /apis/agones.dev/v1/namespaces/euc/gameservers/{FLEET_SELF_CHECK_NAME} HTTP/1.1")
        );
        assert!(seen[0].head.contains("authorization: Bearer "));
    }

    for status in [401, 403] {
        let api = FakeApi::start_tls("127.0.0.1", vec![Reply::Json(status, "{}".into())], &leaf);
        let volume = Volume::new(&ca, Some(TOKEN));
        let (got, health) = check(&api, &volume);
        assert_eq!(got, Err(FleetError::Unauthorized), "{status}");
        assert_eq!(health.get(), FleetApiStatus::Refused);
    }
    let api = FakeApi::start_tls("127.0.0.1", vec![Reply::Json(404, "{}".into())], &leaf);
    let (got, _) = check(&api, &Volume::new(&other, Some(TOKEN)));
    assert_eq!(got, Err(FleetError::Untrusted), "a wrong CA");
    let (got, _) = check(&api, &Volume::new(&ca, None));
    assert_eq!(got, Err(FleetError::Unauthorized), "a missing token");
    assert!(api.received().is_empty());

    // A refused connection: the service serves on, unreachable, and retries.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = closed.local_addr().unwrap();
    drop(closed);
    let volume = Volume::new(&ca, Some(TOKEN));
    let fleet = std::sync::Arc::new(
        AgonesFleet::in_cluster(
            addr,
            volume.files.clone(),
            "euc",
            "euc-fleet",
            IMAGE,
            Duration::from_secs(2),
        )
        .unwrap(),
    );
    let health = FleetApiHealth::default();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let got = rt.block_on(check_fleet_api(
        fleet,
        health.clone(),
        Duration::from_millis(50),
        move |line: &str| sink.lock().unwrap().push(line.to_string()),
    ));
    assert_eq!(got, Ok(()));
    assert_eq!(health.get(), FleetApiStatus::Unreachable);
    assert_eq!(
        *lines.lock().unwrap(),
        ["fleet API self-check: the API is unreachable; retrying"]
    );

    // A 503, then the API answers: the background retry turns it ready.
    let api = FakeApi::start_tls(
        "127.0.0.1",
        vec![
            Reply::Json(503, "{}".into()),
            Reply::Json(503, "{}".into()),
            Reply::Json(404, "{}".into()),
        ],
        &leaf,
    );
    let volume = Volume::new(&ca, Some(TOKEN));
    let health = FleetApiHealth::default();
    rt.block_on(async {
        let fleet = std::sync::Arc::new(fleet_for(&api, &volume));
        let got = check_fleet_api(
            fleet,
            health.clone(),
            Duration::from_millis(50),
            |_: &str| {},
        )
        .await;
        assert_eq!(got, Ok(()));
        assert_eq!(health.get(), FleetApiStatus::Unreachable);
        for _ in 0..100 {
            if health.get() == FleetApiStatus::Ok {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert_eq!(health.get(), FleetApiStatus::Ok);
    assert_eq!(api.received().len(), 3);
}
