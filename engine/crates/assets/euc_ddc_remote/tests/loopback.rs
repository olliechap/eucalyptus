//! `RemoteShare` against the loopback server: hits, misses, batches, failures and the S3 and
//! HTTPS paths. No test reaches past 127.0.0.1.

use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_ddc::{CacheKey, DerivedDataCache, SharedCache};
use euc_ddc_remote::loopback::{LoopbackServer, Mode};
use euc_ddc_remote::{open_shared, RemoteEnv, RemoteKind, RemoteOptions, RemoteShare};
use euc_tls::TlsRoots;

/// AWS's published example keys: they open nothing anywhere.
const EXAMPLE_ACCESS: &str = "AKIAIOSFODNN7EXAMPLE";
const EXAMPLE_SECRET: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

fn key(n: u32) -> CacheKey {
    CacheKey::builder("remote-test", 1)
        .input("n", &n.to_le_bytes())
        .finish()
}

fn options() -> RemoteOptions {
    RemoteOptions {
        timeout: Duration::from_secs(5),
        ..RemoteOptions::default()
    }
}

fn none() -> RemoteEnv {
    RemoteEnv::default()
}

fn object_path(base: &str, key: &CacheKey) -> String {
    let hex = key.to_hex();
    format!("{base}/v1/entries/{}/{hex}", &hex[..2])
}

#[test]
fn http_hits_misses_and_keep_alive() {
    let server = LoopbackServer::start();
    let share = RemoteShare::open(&server.url("/team/ddc"), true, &options(), &none()).unwrap();
    assert_eq!(share.kind(), RemoteKind::Http);
    assert!(share.write_behind());
    assert_eq!(share.get(&key(1)).unwrap(), None);
    assert!(!share.contains(&key(1)).unwrap());
    share.put(&key(1), b"entry one").unwrap();
    assert_eq!(
        share.get(&key(1)).unwrap().as_deref(),
        Some(b"entry one".as_slice())
    );
    assert!(share.contains(&key(1)).unwrap());
    // The folder layout, under the address's path.
    assert_eq!(
        server.object(&object_path("/team/ddc", &key(1))).as_deref(),
        Some(b"entry one".as_slice())
    );
    // The writer's probe and every request since went over one kept-alive connection.
    assert_eq!(server.connections(), 1);
    let methods: Vec<String> = server.requests().iter().map(|r| r.method.clone()).collect();
    assert_eq!(methods, ["HEAD", "GET", "HEAD", "PUT", "GET", "HEAD"]);
}

#[test]
fn put_if_absent_never_replaces() {
    let server = LoopbackServer::start();
    let share = RemoteShare::open(&server.url(""), true, &options(), &none()).unwrap();
    assert!(share.put_if_absent(&key(1), b"first").unwrap());
    assert!(!share.put_if_absent(&key(1), b"second").unwrap());
    assert_eq!(
        share.get(&key(1)).unwrap().as_deref(),
        Some(b"first".as_slice())
    );
    let puts: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "PUT")
        .collect();
    assert_eq!(puts.len(), 1, "the HEAD spared the second upload");
    assert_eq!(puts[0].header("if-none-match"), Some("*"));
    // Racing a writer that got there between the HEAD and the PUT: 412 is "already there".
    server.set_mode(Mode::Status(412));
    assert!(share.put(&key(2), b"x").is_err());
    server.set_mode(Mode::Normal);
    assert!(share.put(&key(2), b"x").is_ok());
}

#[test]
fn contains_many_batches_and_survives_a_server_that_closes() {
    let server = LoopbackServer::start();
    let share = RemoteShare::open(&server.url("/ddc"), false, &options(), &none()).unwrap();
    let keys: Vec<CacheKey> = (0..300).map(key).collect();
    for k in keys.iter().step_by(2) {
        server.set_object(&object_path("/ddc", k), b"x".to_vec());
    }
    let expected: Vec<bool> = (0..300).map(|n| n % 2 == 0).collect();
    assert_eq!(share.contains_many(&keys).unwrap(), expected);
    let first = server.connections();
    assert!(first <= 8, "{first} connections for one batch");
    // A server that closes after every seven answers: the unanswered HEADs go again.
    server.close_every(7);
    assert_eq!(share.contains_many(&keys).unwrap(), expected);
    assert!(server.connections() > first);
    assert_eq!(share.contains_many(&[]).unwrap(), Vec::<bool>::new());
    assert_eq!(share.contains_many(&keys[..1]).unwrap(), vec![true]);
    // One refused answer fails the batch, which the cache counts as one error.
    server.close_every(0);
    server.set_mode(Mode::Status(500));
    assert!(share.contains_many(&keys).is_err());
}

#[test]
#[allow(clippy::disallowed_methods)] // Times the timeout on the wall clock; not sim code.
fn a_silent_server_times_out() {
    let server = LoopbackServer::start();
    server.set_mode(Mode::Silent);
    let opts = RemoteOptions {
        timeout: Duration::from_millis(200),
        ..RemoteOptions::default()
    };
    let share = RemoteShare::open(&server.url(""), false, &opts, &none()).unwrap();
    let start = Instant::now();
    let err = share.get(&key(1)).unwrap_err();
    assert!(err.to_string().contains("timed out"), "{err}");
    assert!(share.contains_many(&[key(1), key(2), key(3)]).is_err());
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{:?}",
        start.elapsed()
    );
    // A writer that cannot reach the cache fails at open.
    let err = RemoteShare::open(&server.url(""), true, &opts, &none()).unwrap_err();
    assert!(err.to_string().contains("first request"), "{err}");
}

/// APIPE-44: a server that sends a byte inside every socket timeout is still cut off when the
/// whole request has taken `ddc.shared_timeout_ms`.
#[test]
#[allow(clippy::disallowed_methods)] // Times the deadline on the wall clock; not sim code.
fn a_dribbling_server_is_cut_off_at_the_deadline() {
    let server = LoopbackServer::start();
    server.set_mode(Mode::Dribble);
    let opts = RemoteOptions {
        timeout: Duration::from_millis(300),
        ..RemoteOptions::default()
    };
    let share = RemoteShare::open(&server.url(""), false, &opts, &none()).unwrap();
    let start = Instant::now();
    // Without the deadline the body takes 1,024 bytes at 20 ms: about 20 s.
    let err = share.get(&key(1)).unwrap_err();
    assert!(err.to_string().contains("timed out"), "{err}");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    // The next request starts its own time, on a new connection, and is cut off the same way.
    let start = Instant::now();
    assert!(share.get(&key(2)).is_err());
    assert!(start.elapsed() < Duration::from_secs(3));
    // A server that answers normally is unaffected.
    server.set_mode(Mode::Normal);
    assert_eq!(share.get(&key(3)).unwrap(), None);
}

#[test]
fn bad_answers_are_errors() {
    let server = LoopbackServer::start();
    let share = RemoteShare::open(&server.url(""), false, &options(), &none()).unwrap();
    server.set_mode(Mode::Garbage);
    assert!(share
        .get(&key(1))
        .unwrap_err()
        .to_string()
        .contains("bad response"));
    server.set_mode(Mode::Status(500));
    assert!(share
        .get(&key(1))
        .unwrap_err()
        .to_string()
        .contains("HTTP 500"));
    server.set_mode(Mode::Status(403));
    let err = share.contains(&key(1)).unwrap_err();
    assert!(err.to_string().contains("credentials"), "{err}");
    server.set_mode(Mode::Hangup);
    assert!(share.get(&key(1)).is_err());
    // Nothing failed for good: the next answer is read.
    server.set_mode(Mode::Normal);
    assert_eq!(share.get(&key(1)).unwrap(), None);
}

#[test]
fn oversize_bodies_are_refused_before_they_are_read() {
    let server = LoopbackServer::start();
    let opts = RemoteOptions {
        max_entry_bytes: 1 << 20,
        ..options()
    };
    let share = RemoteShare::open(&server.url(""), false, &opts, &none()).unwrap();
    server.set_mode(Mode::HugeLength);
    let err = share.get(&key(1)).unwrap_err();
    assert!(
        err.to_string().contains("99999999999 bytes is over"),
        "{err}"
    );
    server.set_mode(Mode::HugeChunked);
    let err = share.get(&key(1)).unwrap_err();
    assert!(
        err.to_string().contains("over the 1048576-byte cap"),
        "{err}"
    );
    server.set_mode(Mode::Normal);
    server.set_object(&object_path("", &key(2)), vec![7; (1 << 20) + 1]);
    assert!(share.get(&key(2)).is_err());
    server.set_object(&object_path("", &key(3)), vec![7; 1 << 20]);
    assert_eq!(share.get(&key(3)).unwrap().map(|b| b.len()), Some(1 << 20));
}

fn s3_env(server: &LoopbackServer, secret: &str) -> RemoteEnv {
    let endpoint = server.url("");
    RemoteEnv::from_pairs([
        ("AWS_ACCESS_KEY_ID", EXAMPLE_ACCESS),
        ("AWS_SECRET_ACCESS_KEY", secret),
        ("AWS_REGION", "eu-west-2"),
        ("AWS_ENDPOINT_URL", endpoint.as_str()),
    ])
}

#[test]
fn s3_requests_are_signed_path_style() {
    let server = LoopbackServer::start();
    server.require_sigv4(EXAMPLE_ACCESS, EXAMPLE_SECRET, "eu-west-2");
    let env = s3_env(&server, EXAMPLE_SECRET);
    let share = RemoteShare::open("s3://ddc-bucket/game", true, &options(), &env).unwrap();
    assert_eq!(share.kind(), RemoteKind::S3);
    share.put(&key(1), b"signed entry").unwrap();
    assert_eq!(
        share.get(&key(1)).unwrap().as_deref(),
        Some(b"signed entry".as_slice())
    );
    assert!(share.put_if_absent(&key(2), b"two").unwrap());
    assert_eq!(
        share.contains_many(&[key(1), key(2), key(3)]).unwrap(),
        [true, true, false]
    );
    assert!(server
        .object(&object_path("/ddc-bucket/game", &key(1)))
        .is_some());
    let log = server.requests();
    assert!(log.len() >= 7);
    for req in &log {
        assert_eq!(req.signed_ok, Some(true), "{req:?}");
        assert!(req.path.starts_with("/ddc-bucket/game/v1/entries/"));
    }
    let put = log
        .iter()
        .find(|r| r.method == "PUT" && r.header("if-none-match").is_some());
    let auth = put.unwrap().header("authorization").unwrap();
    assert!(auth.contains("SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;"));
    assert!(auth.contains("/eu-west-2/s3/aws4_request"));

    // Wrong keys: the server refuses, and a writer fails at open saying why.
    let wrong = s3_env(&server, "not-the-example-secret");
    let err = RemoteShare::open("s3://ddc-bucket/game", true, &options(), &wrong).unwrap_err();
    assert!(err.to_string().contains("credentials"), "{err}");
    assert!(!err.to_string().contains("not-the-example-secret"), "{err}");
}

#[test]
fn s3_reads_anonymously_without_keys() {
    let server = LoopbackServer::start();
    let endpoint = server.url("");
    let env = RemoteEnv::from_pairs([("AWS_ENDPOINT_URL_S3", endpoint.as_str())]);
    let share = RemoteShare::open("s3://public-ddc", false, &options(), &env).unwrap();
    server.set_object(&object_path("/public-ddc", &key(1)), b"open".to_vec());
    assert_eq!(
        share.get(&key(1)).unwrap().as_deref(),
        Some(b"open".as_slice())
    );
    assert!(server
        .requests()
        .iter()
        .all(|r| r.header("authorization").is_none()));
}

#[test]
fn a_bearer_token_goes_to_an_http_cache() {
    let server = LoopbackServer::start();
    let env = RemoteEnv::from_pairs([
        ("EUC_DDC_HTTP_TOKEN", "test-token-not-a-secret"),
        ("EUC_DDC_HTTP_HOST", "127.0.0.1"),
    ]);
    let share = RemoteShare::open(&server.url("/c"), false, &options(), &env).unwrap();
    share.get(&key(1)).unwrap();
    assert_eq!(
        server.requests()[0].header("authorization"),
        Some("Bearer test-token-not-a-secret")
    );
}

#[test]
fn https_goes_through_euc_tls() {
    let (server, cert) = LoopbackServer::start_tls();
    let opts = RemoteOptions {
        roots: Some(TlsRoots::Pem(cert)),
        ..options()
    };
    let share = RemoteShare::open(&server.url("/tls"), true, &opts, &none()).unwrap();
    share.put(&key(1), b"over tls").unwrap();
    assert_eq!(
        share.get(&key(1)).unwrap().as_deref(),
        Some(b"over tls".as_slice())
    );
    assert_eq!(
        share.contains_many(&[key(1), key(2)]).unwrap(),
        [true, false]
    );
    // The operating system does not trust a self-signed certificate.
    let untrusted = RemoteShare::open(&server.url("/tls"), false, &options(), &none()).unwrap();
    assert!(untrusted
        .get(&key(1))
        .unwrap_err()
        .to_string()
        .contains("TLS"));
}

#[test]
fn the_cache_writes_behind_and_reads_through() {
    let server = LoopbackServer::start();
    let dir = euc_verify_harness::scratch_dir("ddc-remote-cache");
    let shared = open_shared(&server.url("/ddc"), dir.path(), true, &options(), &none())
        .unwrap()
        .unwrap();
    let writer = DerivedDataCache::open(&dir.path().join("w"), 1 << 20)
        .unwrap()
        .with_shared(Arc::clone(&shared), true);
    for n in 0..10 {
        writer
            .put(&key(n), format!("entry {n}").as_bytes())
            .unwrap();
    }
    assert!(writer.flush_shared(Duration::from_secs(10)));
    assert_eq!(writer.stats().shared_puts, 10);
    let reader = DerivedDataCache::open(&dir.path().join("r"), 1 << 20)
        .unwrap()
        .with_shared(
            open_shared(&server.url("/ddc"), dir.path(), false, &options(), &none())
                .unwrap()
                .unwrap(),
            false,
        );
    let keys: Vec<CacheKey> = (0..20).map(key).collect();
    assert_eq!(reader.lookup_shared(&keys), 10);
    server.clear_requests();
    for n in 0..20 {
        assert_eq!(reader.get(&key(n)).is_some(), n < 10);
    }
    // Ten GETs for the hits, nothing for the ten known misses.
    assert_eq!(server.requests().len(), 10);
    assert_eq!(reader.stats().shared_known_misses, 10);
    // A folder still opens through the same call.
    assert!(open_shared("share", dir.path(), true, &options(), &none())
        .unwrap()
        .is_some());
}
