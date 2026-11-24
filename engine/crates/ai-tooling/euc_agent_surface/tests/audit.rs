//! The audit chain: every entry links to the line before it, closed segments are sealed and
//! signed, and an edited or deleted entry is found.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ed25519_dalek::Signer as _;
use euc_agent_surface::{AuditEntry, AuditLog, AuditSettings, ChainProblem, Outcome, Signer};
use serde_json::json;

/// A key made fresh for each test run; none is stored.
struct Key(ed25519_dalek::SigningKey);

impl Key {
    fn new() -> Self {
        let mut seed = [0u8; 32];
        // A test key: real randomness, never on the tick.
        #[allow(clippy::disallowed_methods)]
        getrandom::fill(&mut seed).unwrap();
        Self(ed25519_dalek::SigningKey::from_bytes(&seed))
    }
}

impl Signer for Key {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_audit_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// A log that rolls every `bytes`, sealed with a fresh key.
fn log(dir: &std::path::Path, bytes: u64) -> (AuditLog, [u8; 32]) {
    let key = Arc::new(Key::new());
    let public = key.public_key();
    let log = AuditLog::at(dir.join("audit.jsonl"))
        .with_settings(AuditSettings {
            segment_bytes: bytes,
            ..AuditSettings::default()
        })
        .with_signer(key);
    (log, public)
}

fn write(log: &AuditLog, count: usize) {
    for n in 0..count {
        log.append(&AuditEntry::new("test", "asset_list", &json!({ "n": n })))
            .unwrap();
    }
}

#[test]
fn segment_rolls_at_size() {
    let dir = dir("roll");
    let (log, key) = log(&dir, 600);
    write(&log, 12);
    assert!(log.segment(1).is_file() && log.segment(2).is_file());
    let report = log.verify(Some(&key));
    assert!(report.is_clean(), "{:?}", report.problems);
    assert_eq!(report.entries, 12);
    assert!(report.segments >= 3);
    let tail = log.tail(100);
    assert_eq!(tail.len(), 12, "the tail reads back through the segments");
    let seqs: Vec<u64> = tail.iter().map(|e| e.seq.unwrap()).collect();
    assert_eq!(
        seqs,
        (0..12).collect::<Vec<u64>>(),
        "sequence numbers run on across segments"
    );
    assert_eq!(log.count(), 12, "headers and seals are not counted");
    // Another key does not pass for the one that sealed the log.
    let other = Key::new().public_key();
    assert!(log
        .verify(Some(&other))
        .problems
        .iter()
        .all(|p| matches!(p, ChainProblem::WrongKey { .. })));
    fs::remove_dir_all(&dir).unwrap();
}

static NOW: AtomicU64 = AtomicU64::new(1_000_000);

#[test]
fn segment_rolls_at_age() {
    let dir = dir("age");
    let log = AuditLog::at(dir.join("audit.jsonl"))
        .with_settings(AuditSettings {
            segment_ms: 60_000,
            ..AuditSettings::default()
        })
        .with_clock(|| NOW.load(Ordering::SeqCst));
    write(&log, 2);
    assert!(!log.segment(1).is_file());
    NOW.store(1_060_000, Ordering::SeqCst);
    write(&log, 1);
    assert!(log.segment(1).is_file(), "an hour-old segment rolls");
    let report = log.verify(None);
    assert!(
        report.is_clean(),
        "unsigned seals check by hash: {:?}",
        report.problems
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn edited_entry_breaks_chain() {
    let dir = dir("edit");
    let (log, key) = log(&dir, 1 << 20);
    write(&log, 5);
    let path = log.segment(0);
    let text = fs::read_to_string(&path).unwrap();
    let edited = text.replacen("{\"n\":2}", "{\"n\":7}", 1);
    assert_ne!(text, edited);
    fs::write(&path, edited).unwrap();
    let report = log.verify(Some(&key));
    assert_eq!(
        report.problems,
        vec![ChainProblem::BrokenLink {
            segment: 0,
            line: 5
        }],
        "the entry after the edited one no longer links"
    );
    // An edit inside a sealed segment breaks its seal, even with the chain rebuilt around it.
    let dir2 = self::dir("edit_sealed");
    let (sealed, key) = self::log(&dir2, 600);
    write(&sealed, 8);
    let closed = sealed.segment(1);
    let text = fs::read_to_string(&closed).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let mut entry: AuditEntry = serde_json::from_str(lines[lines.len() - 2]).unwrap();
    entry.outcome = Outcome::Denied;
    let mut rebuilt: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let at = rebuilt.len() - 2;
    rebuilt[at] = serde_json::to_string(&entry).unwrap();
    fs::write(&closed, rebuilt.join("\n") + "\n").unwrap();
    let report = sealed.verify(Some(&key));
    assert!(
        report
            .problems
            .contains(&ChainProblem::BadSeal { segment: 1 }),
        "{:?}",
        report.problems
    );
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&dir2).unwrap();
}

#[test]
fn deleted_entry_detected() {
    let dir = dir("delete");
    let (log, key) = log(&dir, 1 << 20);
    write(&log, 5);
    let path = log.segment(0);
    let text = fs::read_to_string(&path).unwrap();
    let kept: Vec<&str> = text
        .lines()
        .enumerate()
        .filter(|(i, _)| *i != 3)
        .map(|(_, l)| l)
        .collect();
    fs::write(&path, kept.join("\n") + "\n").unwrap();
    let problems = log.verify(Some(&key)).problems;
    assert!(
        problems.contains(&ChainProblem::BrokenLink {
            segment: 0,
            line: 4
        }),
        "{problems:?}"
    );
    assert!(problems.contains(&ChainProblem::SeqGap {
        segment: 0,
        expected: 2,
        found: 3
    }));
    // A whole closed segment removed from the middle is found too.
    let dir2 = self::dir("delete_segment");
    let (rolled, key) = self::log(&dir2, 600);
    write(&rolled, 12);
    let newest = rolled.segment(1);
    fs::remove_file(&newest).unwrap();
    fs::rename(rolled.segment(2), &newest).unwrap();
    if rolled.segment(3).is_file() {
        fs::rename(rolled.segment(3), rolled.segment(2)).unwrap();
    }
    let problems = rolled.verify(Some(&key)).problems;
    assert!(
        problems.contains(&ChainProblem::SegmentGap { segment: 0 }),
        "{problems:?}"
    );
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&dir2).unwrap();
}

#[test]
fn servers_with_their_own_keys_share_a_log() {
    let dir = dir("two_keys");
    let (first, _) = log(&dir, 600);
    write(&first, 8);
    assert!(
        first.segment(1).is_file(),
        "the first server sealed a segment"
    );
    let (second, second_key) = log(&dir, 600);
    write(&second, 6);
    let report = second.verify(None);
    assert!(report.is_clean(), "{:?}", report.problems);
    // Asking for one key finds the segments the other server sealed.
    assert!(!second.verify(Some(&second_key)).is_clean());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn old_jsonl_still_reads() {
    let dir = dir("legacy");
    fs::create_dir_all(&dir).unwrap();
    // Lines as the log wrote them before chaining: no header, no seq, no prev.
    let old = [
        r#"{"at_ms":1,"client":"claude-code","tool":"engine_status","args":{},"outcome":"ok","duration_us":5}"#,
        r#"{"at_ms":2,"client":"claude-code","tool":"tasks_update","args":{"id":3},"outcome":"denied","error":"no","duration_us":1}"#,
    ];
    fs::write(dir.join("audit.jsonl"), old.join("\n") + "\n").unwrap();
    let (log, key) = log(&dir, 1 << 20);
    let tail = log.tail(10);
    assert_eq!(tail.len(), 2);
    assert_eq!(tail[1].outcome, Outcome::Denied);
    assert_eq!(tail[1].seq, None);
    // The next append starts a chained segment; the old file is kept as a legacy segment.
    write(&log, 2);
    assert!(log.segment(1).is_file());
    let report = log.verify(Some(&key));
    assert!(report.is_clean(), "{:?}", report.problems);
    assert_eq!(report.legacy_segments, 1);
    assert_eq!(report.entries, 4);
    assert_eq!(log.tail(10).len(), 4);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn several_writers_share_one_chain() {
    let dir = dir("writers");
    let (log, key) = log(&dir, 4096);
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let log = log.clone();
            std::thread::spawn(move || write(&log, 25))
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let report = log.verify(Some(&key));
    assert!(report.is_clean(), "{:?}", report.problems);
    assert_eq!(report.entries, 100);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_long_tool_name_neither_rolls_nor_breaks_the_chain() {
    // A client sends the tool name, unknown names included, and over HTTP it can be megabytes.
    let dir = dir("long_name");
    let (log, key) = log(&dir, AuditSettings::default().segment_bytes);
    write(&log, 2);
    let name = "x".repeat(64 * 1024);
    let mut entry = AuditEntry::new(&"c".repeat(64 * 1024), &name, &json!({}));
    entry.outcome = Outcome::Error;
    entry.token = Some("t".repeat(64 * 1024));
    log.append(&entry).unwrap();
    write(&log, 2);
    assert!(!log.segment(1).is_file(), "nothing rolled");
    let report = log.verify(Some(&key));
    assert!(report.is_clean(), "{:?}", report.problems);
    let tail = log.tail(10);
    let seqs: Vec<u64> = tail.iter().map(|e| e.seq.unwrap()).collect();
    assert_eq!(
        seqs,
        (0..5).collect::<Vec<u64>>(),
        "the next seq follows on"
    );
    assert!(tail[2].tool.len() <= 256 && tail[2].tool.starts_with("xxx"));
    assert!(tail[2].client.len() <= 256);
    assert!(tail[2].token.as_ref().unwrap().len() <= 256);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_last_seq_with_no_successor_starts_a_new_segment() {
    // A damaged or crafted live segment whose last entry holds the largest seq. Adding one
    // overflowed, a panic inside `Registry::call` in a build with overflow checks.
    let dir = dir("max_seq");
    let (log, _) = log(&dir, AuditSettings::default().segment_bytes);
    write(&log, 1);
    let text = fs::read_to_string(log.path()).unwrap();
    assert!(text.contains("\"seq\":0,"), "{text}");
    fs::write(
        log.path(),
        text.replace("\"seq\":0,", &format!("\"seq\":{},", u64::MAX)),
    )
    .unwrap();
    write(&log, 2);
    assert!(
        log.segment(1).is_file(),
        "the damaged segment was sealed and rolled"
    );
    let live: Vec<u64> = fs::read_to_string(log.path())
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
        .filter_map(|entry| entry.seq)
        .collect();
    assert_eq!(live, [0, 1], "the chain starts again at 0");
    // The restart is a gap `verify` reports; the edited entry is reported too.
    assert!(!log.verify(None).is_clean());
    fs::remove_dir_all(&dir).unwrap();
}
