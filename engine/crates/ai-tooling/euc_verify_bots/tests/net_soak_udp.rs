//! The net soak over real UDP (MCP-23 PR 2b), on short runs that judge nothing a slow host can
//! break: the report's shape, the flooder's marking, the key never shown, and `net-soak` leaving
//! no child on SIGINT, SIGTERM and SIGKILL.
//!
//! The children are the `eucalyptus-session` beside `net-soak` in this target directory, as in a
//! real run (`xtask ci` builds it before the tests). Debug children run late on a small host, so
//! these runs check what was assembled, never the verdict.
//!
//! **How the key test finds the key.** The key is drawn in the process that opens the session,
//! and `euc_verify_scenes`'s `test-hooks` tap (a dev-dependency here only; `xtask
//! check-test-hooks` shows it is in no normal build) records it there. So the test re-runs this
//! test binary as a helper that does what `net-soak` does, with the same
//! [`net_soak_udp::run`]: it opens the session, prints the summary, writes the report file, and
//! only then prints the tapped key on a line of its own. The helper also reads every child's
//! `cmdline` and `environ` while the run is live, and the record lines through the same tap. The
//! outer test greps the helper's stdout, its stderr (which the children inherit) and the report
//! file for the key's forms.

// Waiting on processes reads the wall clock.
#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use euc_verify_bots::net_soak::{project_root, SoakBudgets};
use euc_verify_bots::net_soak_udp::{self, from_now, Flood, Stop, UdpSoakConfig, UdpSoakReport};
use euc_verify_bots::scenes::process::{start_time, still_running, Launcher};
use euc_verify_bots::scenes::udp::test_hooks;
use euc_verify_bots::HostRule;

fn serial() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The `eucalyptus-session` beside `net-soak`.
fn session_exe() -> PathBuf {
    let exe = Path::new(env!("CARGO_BIN_EXE_net-soak")).with_file_name(format!(
        "eucalyptus-session{}",
        std::env::consts::EXE_SUFFIX
    ));
    assert!(
        exe.exists(),
        "{} is not built: `cargo build -p euc_engine_mcp --bin eucalyptus-session` (xtask ci does)",
        exe.display()
    );
    exe
}

fn launcher() -> Launcher {
    Launcher {
        exe: session_exe(),
        root: project_root(),
        workers: 1,
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_net_soak_udp_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn soak(config: &UdpSoakConfig) -> UdpSoakReport {
    let budgets = SoakBudgets::from_specs(&project_root()).unwrap();
    let never = || None;
    let stop = Stop {
        requested: &never,
        deadline: from_now(config.deadline()),
    };
    net_soak_udp::run(config, &budgets, HostRule::default(), &launcher(), &stop)
}

/// C20: a short run assembles every part of the report; the verdict is not checked.
#[test]
fn a_short_udp_soak_assembles_a_full_report() {
    let _one = serial();
    let report = soak(&UdpSoakConfig::gate(2, 6, 1));
    let shown = report.summary();
    assert_eq!(report.not_started, None, "{shown}");
    assert_eq!(report.stopped, None, "{shown}");
    assert_eq!(report.transport, "udp");
    assert!(!report.deterministic);
    assert_eq!(report.clients.len(), 2, "{shown}");
    assert!(report.server_ticks > 0, "{shown}");
    for row in &report.clients {
        assert!(row.down_packets > 0, "{shown}");
        assert!(row.rtt_ms > 0.0, "{shown}");
        assert!(row.end_distance_m.is_finite(), "{shown}");
        // NETC-28: the prediction row crosses from the child, counted from its first tick.
        assert!(row.prediction.predicted_ticks > 0, "{shown}");
        assert!(row.prediction.compared > 0, "{shown}");
        assert_eq!(row.prediction.ring_ticks, 16, "{shown}");
    }
    assert!(report.convergence.settle_ticks >= 240, "{shown}");
    assert!(report.convergence.settle_ticks <= 300, "{shown}");
    assert!(!report.windows.is_empty(), "{shown}");
    assert!(!report.anticheat.validator_names.is_empty(), "{shown}");
    assert!(!report.confirm_ticks.judged);
    assert!(report.unfired_shots.strict_judged);
    assert!(report.host.samples > 100, "{shown}");
    assert!(report.host.session_cpu_share.is_some(), "{shown}");
    assert!(report.children_peak_rss_mb > 0, "{shown}");
    assert!(report.kernel_drops.total.is_some(), "{shown}");
    assert!(report.kernel_drops.judged && !report.kernel_drops.flooded);
    assert_eq!(report.flood, None);
    assert!(serde_json::to_string(&report).unwrap().len() < 1_000_000);
    assert!(
        shown.contains("real sockets on one host's loopback"),
        "{shown}"
    );
}

/// C16 and #465 F4g: a run past the driver's own deadline stops, says so, and leaves no child.
#[test]
fn the_drivers_deadline_closes_the_session() {
    let _one = serial();
    let config = UdpSoakConfig::gate(2, 30, 1);
    let budgets = SoakBudgets::from_specs(&project_root()).unwrap();
    let never = || None;
    let stop = Stop {
        requested: &never,
        deadline: from_now(Duration::ZERO),
    };
    let report = net_soak_udp::run(&config, &budgets, HostRule::default(), &launcher(), &stop);
    let shown = report.summary();
    let why = report.stopped.clone().unwrap_or_default();
    assert!(why.contains("deadline"), "{shown}");
    assert!(!report.passed, "{shown}");
    assert!(
        children_of(std::process::id()).is_empty(),
        "a child outlived the run: {:?}",
        children_of(std::process::id())
    );
}

/// MCP-45: a signal that comes while the session is still starting stops the run there, instead
/// of after the start, which a busy host can make longer than the 30 s the signal tests allow.
#[test]
fn a_stop_while_the_session_opens_closes_it() {
    let _one = serial();
    let config = UdpSoakConfig::gate(2, 30, 1);
    let budgets = SoakBudgets::from_specs(&project_root()).unwrap();
    // The signal comes once the first child runs.
    let me = std::process::id();
    let seen = std::cell::Cell::new(false);
    let requested = || {
        seen.set(seen.get() || !children_of(me).is_empty());
        seen.get().then_some(("SIGTERM", 15))
    };
    let stop = Stop {
        requested: &requested,
        deadline: from_now(Duration::from_secs(300)),
    };
    let report = net_soak_udp::run(&config, &budgets, HostRule::default(), &launcher(), &stop);
    let shown = report.summary();
    assert!(report.not_started.is_some(), "it opened first: {shown}");
    let why = report.stopped.clone().unwrap_or_default();
    assert!(why.starts_with("SIGTERM"), "{shown}");
    assert_eq!(report.exit_code(), 128 + 15, "{shown}");
    assert!(
        children_of(me).is_empty(),
        "a child outlived the run: {:?}",
        children_of(me)
    );
}

/// C20: a flooder of at most 2 s and 50,000 datagrams marks the run, and its kernel drops are
/// reported, not judged.
#[test]
fn a_flooder_is_reported_not_judged() {
    let _one = serial();
    let report = soak(&UdpSoakConfig {
        flood: Some(Flood {
            rate_per_s: 25_000,
            payload_bytes: 200,
            max_s: Some(2),
            max_datagrams: Some(50_000),
        }),
        ..UdpSoakConfig::gate(2, 4, 2)
    });
    let shown = report.summary();
    assert_eq!(report.not_started, None, "{shown}");
    let flood = report.flood.as_ref().expect("the flood row");
    assert!(flood.sent > 0 && flood.sent <= 50_000, "{shown}");
    assert!(flood.seconds <= 3.0, "{shown}");
    assert!(report.kernel_drops.flooded, "{shown}");
    assert!(!report.kernel_drops.judged, "{shown}");
    assert!(
        report
            .failures
            .iter()
            .all(|f| f.criterion != "kernel_drops"),
        "{shown}"
    );
    assert!(shown.contains("FLOODED"), "{shown}");
    assert!(shown.contains("with a flooder"), "{shown}");
}

// ---------- the key (C18, L7) ----------

/// Standard base64, with padding.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Every form of the key a log could hold.
fn forms(key: &[u8]) -> Vec<String> {
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let b64 = base64(key);
    let decimal: Vec<String> = key.iter().map(u8::to_string).collect();
    vec![
        hex.clone(),
        hex.to_uppercase(),
        format!("{key:?}"),
        decimal.join(", "),
        decimal.join(","),
        b64.trim_end_matches('=').to_string(),
        b64.trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_"),
    ]
}

fn found(forms: &[String], text: &str) -> Option<String> {
    forms.iter().find(|f| text.contains(f.as_str())).cloned()
}

/// `(state, parent pid)` of `pid`.
fn stat(pid: u32) -> Option<(char, u32)> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &text[text.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some((
        fields.first()?.chars().next()?,
        fields.get(1)?.parse().ok()?,
    ))
}

/// The live `eucalyptus-session` children of `parent`, by pid and start time.
fn children_of(parent: u32) -> Vec<(u32, u64)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        if !comm.starts_with("eucalyptus-sess") {
            continue;
        }
        if let Some((state, ppid)) = stat(pid)
            && ppid == parent
            && state != 'Z'
            && let Some(start) = start_time(pid)
        {
            out.push((pid, start));
        }
    }
    out
}

/// The helper: what `net-soak` does with one client, by `EUC_NET_SOAK_HELPER` (a directory).
/// Not a test of its own: it returns at once without the variable.
#[test]
fn helper_soak() {
    let Some(dir) = std::env::var_os("EUC_NET_SOAK_HELPER") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let _ = test_hooks::take_session_keys();
    let _ = test_hooks::take_record_lines();
    // While the run is live: the key, once drawn, and every child's argv and environment.
    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let watcher = std::thread::spawn(move || {
        let me = std::process::id();
        let mut key = None;
        let mut seen: Vec<(u32, String)> = Vec::new();
        while !flag.load(Ordering::Relaxed) {
            if key.is_none() {
                key = test_hooks::take_session_keys()
                    .first()
                    .map(|k| k.0.to_vec());
            }
            for (pid, _) in children_of(me) {
                if seen.iter().any(|(p, _)| *p == pid) {
                    continue;
                }
                let mut text = String::new();
                for file in ["cmdline", "environ"] {
                    let bytes = std::fs::read(format!("/proc/{pid}/{file}")).unwrap_or_default();
                    text += &String::from_utf8_lossy(&bytes);
                }
                seen.push((pid, text));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        (key, seen)
    });
    let report = soak(&UdpSoakConfig::gate(1, 3, 3));
    print!("{}", report.summary());
    std::fs::write(
        dir.join("net_soak_udp.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
    done.store(true, Ordering::Relaxed);
    let (key, seen) = watcher.join().unwrap();
    let key = key.expect("the tap saw no key");
    assert_eq!(key.len(), 32);
    let forms = forms(&key);
    assert!(seen.len() >= 2, "the watcher saw {} children", seen.len());
    for (pid, text) in &seen {
        assert_eq!(
            found(&forms, text),
            None,
            "the key is in child {pid}'s argv or environment"
        );
    }
    let records = test_hooks::take_record_lines();
    assert!(!records.is_empty(), "no record line was read");
    for line in &records {
        assert_eq!(found(&forms, line), None, "the key is in a record line");
    }
    println!("TAPPED {}", serde_json::to_string(&key).unwrap());
}

#[test]
fn the_session_key_is_never_shown_by_net_soak() {
    let _one = serial();
    let dir = scratch("key");
    let stderr = std::fs::File::create(dir.join("stderr.txt")).unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_soak", "--nocapture", "--test-threads=1"])
        .env("EUC_NET_SOAK_HELPER", &dir)
        .stdin(Stdio::null())
        .stderr(Stdio::from(stderr))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = std::fs::read_to_string(dir.join("stderr.txt")).unwrap();
    assert!(
        out.status.success(),
        "the helper failed:\n{stdout}\n{stderr}"
    );
    let at = stdout.find("TAPPED ").expect("no TAPPED line");
    let key: Vec<u8> = serde_json::from_str(stdout[at + 7..].lines().next().unwrap()).unwrap();
    let forms = forms(&key);
    let shown = &stdout[..at];
    assert!(shown.contains("net soak over UDP"), "{shown}");
    assert_eq!(found(&forms, shown), None, "the key is on stdout");
    assert_eq!(found(&forms, &stderr), None, "the key is on stderr");
    let report = std::fs::read_to_string(dir.join("net_soak_udp.json")).unwrap();
    assert!(report.contains("\"transport\": \"udp\""));
    assert_eq!(found(&forms, &report), None, "the key is in the report");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- signals (C16) ----------

struct NetSoak {
    child: std::process::Child,
    children: Vec<(u32, u64)>,
}

impl NetSoak {
    /// Starts `net-soak` over UDP and waits until its server and both clients run, and a little
    /// more so the run is measuring.
    fn start(dir: &Path) -> Self {
        let _ = session_exe();
        let mut child = Command::new(env!("CARGO_BIN_EXE_net-soak"))
            .args(["--transport", "udp", "--scratch", "--seconds", "120"])
            .args(["--clients", "2", "--seed", "4", "--out"])
            .arg(dir.join("net_soak_udp.json"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let by = Instant::now() + Duration::from_secs(120);
        let children = loop {
            let found = children_of(child.id());
            if found.len() == 3 {
                break found;
            }
            if let Ok(Some(status)) = child.try_wait() {
                panic!("net-soak ended before its session opened: {status}");
            }
            assert!(Instant::now() < by, "net-soak's session did not open");
            std::thread::sleep(Duration::from_millis(100));
        };
        std::thread::sleep(Duration::from_secs(3));
        Self { child, children }
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args([&format!("-{name}"), &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// Its exit code, within `within`.
    fn exit(&mut self, within: Duration) -> Option<i32> {
        let by = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            assert!(Instant::now() < by, "net-soak did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn assert_children_gone(&self, within: Duration, what: &str) {
        let by = Instant::now() + within;
        loop {
            let alive: Vec<_> = self
                .children
                .iter()
                .filter(|(pid, start)| still_running(*pid, *start))
                .collect();
            if alive.is_empty() {
                return;
            }
            assert!(Instant::now() < by, "{what}: still running: {alive:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stdout(&mut self) -> String {
        let mut text = String::new();
        if let Some(out) = self.child.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                text += &line;
                text.push('\n');
            }
        }
        text
    }
}

impl Drop for NetSoak {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for (pid, start) in &self.children {
            if still_running(*pid, *start) {
                let _ = Command::new("kill")
                    .args(["-KILL", &pid.to_string()])
                    .status();
            }
        }
    }
}

fn a_stop_signal_closes_the_session(name: &str, number: i32) {
    let _one = serial();
    let dir = scratch(name);
    let mut soak = NetSoak::start(&dir);
    soak.signal(name);
    // The run sees the flag within 100 ms; closing reaps every child.
    let code = soak.exit(Duration::from_secs(30));
    assert_eq!(code, Some(128 + number), "{}", soak.stdout());
    // Every child was killed and reaped before net-soak exited.
    soak.assert_children_gone(Duration::ZERO, &format!("when net-soak exited on {name}"));
    let shown = soak.stdout();
    assert!(shown.contains(&format!("stopped: SIG{name}")), "{shown}");
    let report = std::fs::read_to_string(dir.join("net_soak_udp.json")).unwrap();
    assert!(
        report.contains(&format!("\"signal\": {number}")),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sigterm_to_net_soak_leaves_no_child() {
    a_stop_signal_closes_the_session("TERM", 15);
}

#[test]
fn sigint_to_net_soak_leaves_no_child() {
    a_stop_signal_closes_the_session("INT", 2);
}

/// L7: SIGKILL runs nothing in net-soak; its children see stdin close and exit within 2 s.
#[test]
fn sigkill_to_net_soak_leaves_no_child_within_two_seconds() {
    let _one = serial();
    let dir = scratch("kill");
    let mut soak = NetSoak::start(&dir);
    soak.signal("KILL");
    assert_eq!(soak.exit(Duration::from_secs(5)), None);
    soak.assert_children_gone(Duration::from_secs(2), "after net-soak was killed");
    let _ = std::fs::remove_dir_all(&dir);
}
