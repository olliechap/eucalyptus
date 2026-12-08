//! Shared-cache retention on a remote store (APIPE-42), against the loopback server: S3
//! listings across pages, dry runs, signed deletes, the size cap, objects that are not entries,
//! an HTTP cache's refusal and the lifecycle rule. No test reaches past 127.0.0.1, and the only
//! keys are AWS's published examples.

use std::time::{Duration, SystemTime};

use euc_ddc::{prune, CacheKey, RetentionPolicy};
use euc_ddc_remote::loopback::LoopbackServer;
use euc_ddc_remote::{open_prunable, s3_lifecycle_rule, RemoteEnv, RemoteOptions};
use euc_verify_harness::scratch_dir;

/// AWS's published example keys: they open nothing anywhere.
const EXAMPLE_ACCESS: &str = "AKIAIOSFODNN7EXAMPLE";
const EXAMPLE_SECRET: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

const DAY: u64 = 86_400;
/// A fixed "now" for every age: 2026-11-30, midnight UTC.
const NOW: u64 = 1_795_996_800;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW)
}

fn key(n: u32) -> CacheKey {
    CacheKey::builder("prune-test", 1)
        .input("n", &n.to_le_bytes())
        .finish()
}

fn object_path(base: &str, key: &CacheKey) -> String {
    let hex = key.to_hex();
    format!("{base}/v1/entries/{}/{hex}", &hex[..2])
}

/// The example keys, bound to the loopback bucket: the machine names the endpoint its keys go
/// to, and the address names the same one (APIPE-44).
fn keys(server: &LoopbackServer) -> RemoteEnv {
    keys_with(server, EXAMPLE_SECRET)
}

fn keys_with(server: &LoopbackServer, secret: &str) -> RemoteEnv {
    RemoteEnv::from_pairs([
        ("AWS_ACCESS_KEY_ID", EXAMPLE_ACCESS.to_string()),
        ("AWS_SECRET_ACCESS_KEY", secret.to_string()),
        ("AWS_ENDPOINT_URL_S3", format!("http://{}", server.addr())),
    ])
}

fn options() -> RemoteOptions {
    RemoteOptions {
        timeout: Duration::from_secs(5),
        ..RemoteOptions::default()
    }
}

fn s3_url(server: &LoopbackServer) -> String {
    format!(
        "s3://team-ddc/proj?region=us-west-2&endpoint=http://{}&style=path",
        server.addr()
    )
}

/// A signed bucket with entries 0..ages.len(), entry `i` holding `100 + i` bytes written
/// `ages[i]` days ago, plus objects that are not entries.
fn bucket(ages: &[u64]) -> LoopbackServer {
    let server = LoopbackServer::start();
    server.require_sigv4(EXAMPLE_ACCESS, EXAMPLE_SECRET, "us-west-2");
    for (i, days) in ages.iter().enumerate() {
        let path = object_path("/team-ddc/proj", &key(i as u32));
        server.set_object(&path, vec![i as u8; 100 + i]);
        server.set_object_modified(&path, NOW - days * DAY);
    }
    for foreign in [
        "/team-ddc/proj/v1/notes.txt",
        "/team-ddc/proj/v1/entries/ab/not-a-key",
        // An entry key in the wrong shard is not an entry.
        &format!("/team-ddc/proj/v1/entries/zz/{}", key(99).to_hex()),
        &object_path("/team-ddc/other", &key(98)),
    ] {
        server.set_object(foreign, b"keep me".to_vec());
        server.set_object_modified(foreign, 0);
    }
    server
}

#[test]
fn a_dry_run_lists_across_pages_and_deletes_nothing() {
    let ages: Vec<u64> = (0..25).map(|i| i * 3).collect();
    let server = bucket(&ages);
    server.set_list_page(4);
    let before = server.objects();
    let cache = open_prunable(
        &s3_url(&server),
        std::path::Path::new("."),
        false,
        &options(),
        &keys(&server),
    )
    .unwrap();
    let scanned = cache.scan().unwrap();
    assert_eq!(scanned.len(), 25);
    server.clear_requests();
    let report = prune(
        cache.as_ref(),
        &RetentionPolicy::from_settings(30, 0),
        now(),
        false,
    )
    .unwrap();
    // Written 33 to 72 days ago: 14 entries.
    assert_eq!(report.by_age.0, 14);
    assert_eq!(report.oldest, Some(now() - Duration::from_secs(72 * DAY)));
    assert_eq!(report.newest, Some(now()));
    assert_eq!(server.objects(), before);
    let requests = server.requests();
    assert!(requests.iter().all(|r| r.method == "GET"));
    // Seven pages of four, each signed, each asking only for this address's entries.
    assert_eq!(requests.len(), 7);
    for r in &requests {
        assert_eq!(r.signed_ok, Some(true), "{}", r.path);
        assert!(r.path.starts_with("/team-ddc?"), "{}", r.path);
        assert!(
            r.path.contains("prefix=proj%2Fv1%2Fentries%2F"),
            "{}",
            r.path
        );
    }
    assert!(requests[1].path.contains("continuation-token="));
}

#[test]
fn apply_deletes_old_entries_signed_and_nothing_else() {
    let server = bucket(&[40, 31, 3, 0]);
    let foreign: Vec<String> = server
        .objects()
        .keys()
        .filter(|p| !(0..4).any(|i| **p == object_path("/team-ddc/proj", &key(i))))
        .cloned()
        .collect();
    let cache = open_prunable(
        &s3_url(&server),
        std::path::Path::new("."),
        true,
        &options(),
        &keys(&server),
    )
    .unwrap();
    server.clear_requests();
    let report = prune(
        cache.as_ref(),
        &RetentionPolicy::from_settings(30, 0),
        now(),
        true,
    )
    .unwrap();
    assert_eq!(report.removed, (2, 201));
    assert_eq!(report.failed, 0, "{:?}", report.first_error);
    for i in 0..4 {
        let there = server
            .object(&object_path("/team-ddc/proj", &key(i)))
            .is_some();
        assert_eq!(there, i >= 2, "entry {i}");
    }
    for path in &foreign {
        assert!(server.object(path).is_some(), "{path} was deleted");
    }
    let deletes: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "DELETE")
        .collect();
    assert_eq!(deletes.len(), 2);
    assert!(deletes.iter().all(|r| r.signed_ok == Some(true)));
}

#[test]
fn the_size_cap_deletes_the_oldest_writes_first() {
    let server = bucket(&[5, 9, 1, 7, 3]);
    let cache = open_prunable(
        &s3_url(&server),
        std::path::Path::new("."),
        true,
        &options(),
        &keys(&server),
    )
    .unwrap();
    let policy = RetentionPolicy {
        max_age: Duration::from_secs(30 * DAY),
        max_bytes: Some(250),
    };
    let report = prune(cache.as_ref(), &policy, now(), true).unwrap();
    assert_eq!(report.by_size.0, 3);
    let left: Vec<bool> = (0..5)
        .map(|i| {
            server
                .object(&object_path("/team-ddc/proj", &key(i)))
                .is_some()
        })
        .collect();
    assert_eq!(left, [false, false, true, false, true]);
}

#[test]
fn deleting_needs_keys_and_wrong_keys_fail_at_open() {
    let server = bucket(&[40]);
    let none = RemoteEnv::default();
    let err = open_prunable(
        &s3_url(&server),
        std::path::Path::new("."),
        true,
        &options(),
        &none,
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("AWS_ACCESS_KEY_ID"), "{err}");
    let wrong = keys_with(&server, "not-the-example-secret");
    assert!(open_prunable(
        &s3_url(&server),
        std::path::Path::new("."),
        true,
        &options(),
        &wrong
    )
    .is_err());
    // A dry run with wrong keys opens, and its listing is refused with a hint.
    let cache = open_prunable(
        &s3_url(&server),
        std::path::Path::new("."),
        false,
        &options(),
        &wrong,
    )
    .unwrap();
    let err = cache.scan().unwrap_err().to_string();
    assert!(err.contains("403") && err.contains("ListBucket"), "{err}");
    assert!(!err.contains("not-the-example-secret"), "{err}");
}

#[test]
fn an_http_cache_and_an_empty_address_are_refused() {
    let server = LoopbackServer::start();
    let err = open_prunable(
        &server.url("/ddc"),
        std::path::Path::new("."),
        false,
        &options(),
        &RemoteEnv::default(),
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("server's job"), "{err}");
    assert!(server.requests().is_empty());
    assert!(open_prunable(
        "  ",
        std::path::Path::new("."),
        false,
        &options(),
        &RemoteEnv::default()
    )
    .is_err());
}

#[test]
fn a_folder_address_opens_a_folder_share() {
    let dir = scratch_dir("ddc-prune-remote-folder");
    let share = euc_ddc::FolderShare::open(dir.path(), true).unwrap();
    euc_ddc::SharedCache::put(&share, &key(1), b"entry").unwrap();
    let cache = open_prunable(
        "share",
        dir.path().parent().unwrap(),
        false,
        &options(),
        &RemoteEnv::default(),
    );
    // A relative path is under the project root, and a missing folder is an error.
    assert!(cache.is_err());
    let cache = open_prunable(
        dir.path().to_str().unwrap(),
        std::path::Path::new("/nowhere"),
        true,
        &options(),
        &RemoteEnv::default(),
    )
    .unwrap();
    assert_eq!(cache.scan().unwrap().len(), 1);
}

#[test]
fn the_lifecycle_rule_covers_only_the_entries() {
    let rule = s3_lifecycle_rule(
        "s3://team-ddc/game/main?region=eu-west-1",
        30,
        &RemoteEnv::default(),
    )
    .unwrap();
    assert!(
        rule.contains(r#""Prefix": "game/main/v1/entries/""#),
        "{rule}"
    );
    assert!(rule.contains(r#""Days": 30"#), "{rule}");
    assert!(
        rule.contains(r#""ID": "eucalyptus-ddc-game-main""#),
        "{rule}"
    );
    assert!(rule.contains("AbortIncompleteMultipartUpload"), "{rule}");
    let root = s3_lifecycle_rule("s3://team-ddc", 0, &RemoteEnv::default()).unwrap();
    assert!(root.contains(r#""Prefix": "v1/entries/""#), "{root}");
    assert!(root.contains(r#""Days": 1"#), "{root}");
    for not_s3 in ["https://cache.example/ddc", "/mnt/share", ""] {
        assert!(s3_lifecycle_rule(not_s3, 30, &RemoteEnv::default()).is_err());
    }
}
