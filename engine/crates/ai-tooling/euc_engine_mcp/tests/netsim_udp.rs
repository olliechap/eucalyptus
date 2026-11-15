//! MCP-23: networked sessions over real UDP. A server and its clients run as separate
//! `eucalyptus-session` children on 127.0.0.1, free-running on the wall clock.
//!
//! - The session opens, steps by server ticks, reads every side and closes, with `clock:
//!   "wall"`, hashes marked `deterministic: false`, and no port or address in any answer;
//!   `replay_calls` and snapshots are refused.
//! - Every child is gone after a close, after a failed open (one client killed mid-open), and
//!   after its host is killed with SIGKILL. Children are named by pid and start time, so a
//!   reused pid never passes.
//! - The session key is never in a child's argv or environment, an answer, the call log, the
//!   audit or stderr, in hex or base64.
//! - A link change moves the measured round trip.
//! - What the form refuses: the in-process server, `in_process`, an address or port argument,
//!   a second UDP session.
//!
//! These open real sockets (reviews/mcp23-plan-review.md, C20): one UDP session at a time in
//! this binary, at most five children each, every child killed by a guard if a test panics,
//! and a failure to bind fails the test. Nothing is judged on time but the 30 s budgets and C15's
//! 2 s for children to leave after their host dies.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use euc_agent_surface::{CallContext, Grants, Registry};
use euc_engine_mcp::{engine_registry, process_registry, replay_calls, ProcessConfig};
use euc_transport::Key;
use serde_json::{json, Value};

/// One UDP session at a time in this test binary.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The fixed key the key test gives its host.
const TEST_KEY: [u8; 32] = [
    0x9d, 0x41, 0xe2, 0x07, 0xb3, 0x6c, 0x58, 0xf1, 0x2a, 0xc4, 0x7e, 0x93, 0x15, 0xdb, 0x60, 0x8f,
    0x34, 0xa7, 0xee, 0x02, 0x59, 0xb6, 0x1d, 0xc8, 0x73, 0x0a, 0xf5, 0x4b, 0x96, 0x2e, 0xd1, 0x68,
];

struct Project(PathBuf);

impl std::ops::Deref for Project {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn project(name: &str) -> Project {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("euc_mcp_udp_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("config")).unwrap();
    Project(root)
}

fn host(root: &Path, key: Option<Key>) -> Registry {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_eucalyptus-session"));
    let mut config = ProcessConfig::load(root, exe);
    config.pool_size = 0;
    config.udp_test_key = key;
    process_registry(root, Grants::all(), config).unwrap()
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, String> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|output| output.value)
        .map_err(|err| err.to_string())
}

/// A process, by pid and start time (`/proc/<pid>/stat` field 22): a pid the OS reuses for
/// another process is not this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Proc {
    pid: u32,
    start: u64,
}

/// (state, parent pid, start time) from `/proc/<pid>/stat`.
fn stat(pid: u32) -> Option<(char, u32, u64)> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is in parentheses and may hold spaces: split after its last `)`.
    let rest = &text[text.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // `rest` starts at field 3 (state).
    Some((
        fields.first()?.chars().next()?,
        fields.get(1)?.parse().ok()?,
        fields.get(19)?.parse().ok()?,
    ))
}

impl Proc {
    fn of(pid: u64) -> Self {
        let pid = u32::try_from(pid).unwrap();
        let (_, _, start) = stat(pid).expect("a live child");
        Self { pid, start }
    }

    /// Running: the same process, not exited (a zombie has exited).
    fn alive(&self) -> bool {
        stat(self.pid).is_some_and(|(state, _, start)| start == self.start && state != 'Z')
    }

    fn kill(&self) {
        if self.alive() {
            let _ = Command::new("kill")
                .args(["-KILL", &self.pid.to_string()])
                .status();
        }
    }
}

/// Kills every process it holds when dropped, so a failed test leaves no child running.
#[derive(Default)]
struct Reaper(Vec<Proc>);

impl Drop for Reaper {
    fn drop(&mut self) {
        for p in &self.0 {
            p.kill();
        }
    }
}

/// The session's processes from its open answer: the server, then each client.
fn procs(opened: &Value) -> Vec<Proc> {
    let p = &opened["process"];
    std::iter::once(p["server_pid"].as_u64().unwrap())
        .chain(
            p["client_pids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap()),
        )
        .map(Proc::of)
        .collect()
}

/// The `eucalyptus-session` children of `parent` running now.
fn children_of(parent: u32) -> Vec<Proc> {
    session_children(parent, false)
}

/// Children of this process that exited and were never reaped (zombies): a child the host let
/// go of without killing and waiting for it. Only this process can reap them, so none may stay.
fn unreaped() -> Vec<Proc> {
    session_children(std::process::id(), true)
}

fn session_children(parent: u32, zombies: bool) -> Vec<Proc> {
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
        if let Some((state, ppid, start)) = stat(pid)
            && ppid == parent
            && (state == 'Z') == zombies
        {
            out.push(Proc { pid, start });
        }
    }
    out
}

fn assert_all_gone(procs: &[Proc], within: Duration, what: &str) {
    let by = Instant::now() + within;
    loop {
        let alive: Vec<&Proc> = procs.iter().filter(|p| p.alive()).collect();
        if alive.is_empty() {
            return;
        }
        assert!(Instant::now() < by, "{what}: still running: {alive:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A UDP open of `clients` clients.
fn open_args(clients: u64) -> Value {
    json!({ "transport": "udp", "clients": clients, "link": { "latency_ms": 25, "jitter_ms": 1 }, "seed": 3 })
}

#[test]
fn a_udp_session_runs_on_real_sockets() {
    let _one = serial();
    let root = project("runs");
    let mut reaper = Reaper::default();
    let mut server = host(&root, None);
    let opened = call(&mut server, "netsim_open", open_args(2)).unwrap();
    reaper.0 = procs(&opened);
    let id = opened["session"].as_str().unwrap().to_string();
    assert_eq!(opened["transport"], "udp");
    assert_eq!(opened["clock"], "wall");
    assert_eq!(opened["deterministic"], false);
    assert_eq!(opened["scene"], "harness:course");
    for side in ["server", "client:0", "client:1"] {
        assert!(opened["hashes"][side].is_string(), "{side}: {opened}");
        assert!(opened["hash_ticks"][side].is_u64(), "{side}: {opened}");
    }
    // Three processes, none of them this one.
    assert_eq!(reaper.0.len(), 3);
    assert!(reaper.0.iter().all(|p| p.pid != std::process::id()));

    let stepped = call(
        &mut server,
        "session_step",
        json!({ "session": id, "ticks": 30 }),
    )
    .unwrap();
    assert_eq!(stepped["ticks_run"], 30, "{stepped}");
    assert_eq!(stepped["truncated"], false);
    assert!(stepped["tick"].as_u64().unwrap() >= 30, "{stepped}");
    assert_eq!(stepped["clock"], "wall");

    let seen = call(
        &mut server,
        "netsim_observe",
        json!({ "session": id, "side": "client:1" }),
    )
    .unwrap();
    assert_eq!(seen["pawns"].as_array().unwrap().len(), 2, "{seen}");
    assert_eq!(seen["deterministic"], false);

    let stats = call(&mut server, "netsim_stats", json!({ "session": id })).unwrap();
    let socket = &stats["server"]["socket"];
    assert!(socket["backend"].is_string(), "{stats}");
    assert!(socket.get("os_dropped").is_some() && socket["os_dropped_per_thread"].is_array());
    for client in stats["clients"].as_array().unwrap() {
        assert_eq!(client["connected"], true, "{stats}");
        assert_eq!(client["owns_pawn"], true, "{stats}");
        assert!(client.get("os_dropped").is_some(), "{stats}");
    }

    let until = call(
        &mut server,
        "netsim_run_until",
        json!({ "session": id, "player": 0, "side": "client", "axis": "y", "above": -1000.0, "max_ticks": 10 }),
    )
    .unwrap();
    assert_eq!(
        (until["met"].as_bool(), until["ticks_run"].as_u64()),
        (Some(true), Some(0))
    );
    assert_eq!(until["checked_on"], "client:0");

    let log = call(&mut server, "session_call_log", json!({ "session": id })).unwrap();
    assert_eq!(log["transport"], "udp");
    assert_eq!(log["open"]["transport"], "udp");
    assert_eq!(log["calls"].as_array().unwrap().len(), 2, "{log}");
    let err = replay_calls(
        &mut engine_registry(&root, Grants::all()).unwrap(),
        &log,
        &log["open"],
    )
    .unwrap_err();
    assert!(err.contains("loopback"), "{err}");
    let err = call(&mut server, "session_snapshot", json!({ "session": id })).unwrap_err();
    assert!(err.contains("MCP-24"), "{err}");

    // No answer names an address or a port.
    for answer in [&opened, &stepped, &seen, &stats, &log] {
        let text = answer.to_string();
        assert!(
            !text.contains("127.0.0.1") && !text.contains("\"port\""),
            "{text}"
        );
    }

    let closed = call(&mut server, "netsim_close", json!({ "session": id })).unwrap();
    assert_eq!(closed["closed"], id.as_str());
    assert_all_gone(&reaper.0, Duration::ZERO, "after close");
}

#[test]
fn closing_kills_every_child() {
    let _one = serial();
    let root = project("close");
    let mut reaper = Reaper::default();
    let mut server = host(&root, None);
    let opened = call(&mut server, "netsim_open", open_args(1)).unwrap();
    reaper.0 = procs(&opened);
    let id = opened["session"].as_str().unwrap();
    assert!(reaper.0.iter().all(Proc::alive));
    call(&mut server, "session_close", json!({ "session": id })).unwrap();
    // Killed and reaped before the close answers.
    assert_all_gone(&reaper.0, Duration::ZERO, "after session_close");
    assert!(children_of(std::process::id()).is_empty());
    assert_eq!(unreaped(), [], "children left unreaped after session_close");
    let err = call(&mut server, "session_step", json!({ "session": id })).unwrap_err();
    assert!(err.contains(id), "{err}");
}

#[test]
fn a_failed_open_leaves_no_child() {
    let _one = serial();
    let root = project("failed");
    let me = std::process::id();
    // The injected failure: once the server and three clients are running, one client is
    // killed, before the session can finish opening.
    let killer = std::thread::spawn(move || {
        let by = Instant::now() + Duration::from_secs(30);
        let mut seen: Vec<Proc> = Vec::new();
        while Instant::now() < by {
            for p in children_of(me) {
                if !seen.contains(&p) {
                    seen.push(p);
                }
            }
            if seen.len() >= 4 {
                seen[3].kill();
                return seen;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        seen
    });
    let mut server = host(&root, None);
    let err = call(&mut server, "netsim_open", open_args(3)).unwrap_err();
    let seen = killer.join().unwrap();
    let _reaper = Reaper(seen.clone());
    assert_eq!(seen.len(), 4, "the injected failure did not run: {err}");
    assert!(err.contains("did not start"), "{err}");
    assert_all_gone(&seen, Duration::ZERO, "after a failed open");
    assert!(children_of(me).is_empty());
    assert_eq!(unreaped(), [], "children left unreaped after a failed open");
    // The failed open holds no place: another opens.
    let opened = call(&mut server, "netsim_open", open_args(1)).unwrap();
    let _reaper = Reaper(procs(&opened));
    call(
        &mut server,
        "netsim_close",
        json!({ "session": opened["session"] }),
    )
    .unwrap();
}

/// What a helper host does, by `EUC_UDP_HELPER`: `dead` opens a session, prints its pids and
/// waits to be killed; `key` opens one with [`TEST_KEY`], prints its pids, waits for a line on
/// stdin, then runs every tool on it, prints each answer and closes.
#[test]
fn helper_host() {
    let Some(mode) = std::env::var_os("EUC_UDP_HELPER") else {
        return;
    };
    let root = PathBuf::from(std::env::var_os("EUC_UDP_HELPER_ROOT").unwrap());
    let key = (mode == "key").then_some(Key(TEST_KEY));
    let mut server = host(&root, key);
    let opened = call(&mut server, "netsim_open", open_args(2)).unwrap();
    let pids: Vec<u64> = procs(&opened).iter().map(|p| u64::from(p.pid)).collect();
    println!("PIDS {}", serde_json::to_string(&pids).unwrap());
    println!("ANSWER {opened}");
    std::io::stdout().flush().unwrap();
    if mode == "dead" {
        std::thread::sleep(Duration::from_secs(600));
        return;
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let id = opened["session"].clone();
    for (tool, args) in [
        ("session_step", json!({ "session": id, "ticks": 20 })),
        ("netsim_stats", json!({ "session": id })),
        (
            "netsim_observe",
            json!({ "session": id, "side": "client:0" }),
        ),
        (
            "netsim_link_set",
            json!({ "session": id, "link": { "latency_ms": 40 } }),
        ),
        ("session_call_log", json!({ "session": id })),
        ("session_close", json!({ "session": id })),
    ] {
        let answer = call(&mut server, tool, args).unwrap();
        println!("ANSWER {answer}");
    }
    std::io::stdout().flush().unwrap();
}

struct Helper {
    child: std::process::Child,
    lines: BufReader<std::process::ChildStdout>,
}

impl Helper {
    fn start(mode: &str, root: &Path, stderr: Stdio) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "helper_host", "--nocapture", "--test-threads=1"])
            .env("EUC_UDP_HELPER", mode)
            .env("EUC_UDP_HELPER_ROOT", root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap());
        Self { child, lines }
    }

    /// What follows `prefix` on the next line that holds it (the test runner may print its
    /// own words before it on the same line).
    fn line(&mut self, prefix: &str) -> String {
        loop {
            let mut line = String::new();
            assert!(
                self.lines.read_line(&mut line).unwrap() > 0,
                "the helper ended before {prefix}"
            );
            if let Some(at) = line.find(prefix) {
                return line[at + prefix.len()..].trim().to_string();
            }
        }
    }

    fn pids(&mut self) -> Vec<Proc> {
        let pids: Vec<u64> = serde_json::from_str(&self.line("PIDS ")).unwrap();
        pids.into_iter().map(Proc::of).collect()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_dead_host_leaves_no_child() {
    let _one = serial();
    let root = project("dead");
    let mut helper = Helper::start("dead", &root, Stdio::null());
    let procs = helper.pids();
    let _reaper = Reaper(procs.clone());
    assert_eq!(procs.len(), 3);
    assert!(procs.iter().all(Proc::alive));
    // SIGKILL: no destructor runs in the host; the children see stdin close.
    helper.child.kill().unwrap();
    helper.child.wait().unwrap();
    assert_all_gone(&procs, Duration::from_secs(2), "after the host was killed");
}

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

/// Every file under `dir`, as text.
fn texts(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(texts(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            out.push((path, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    out
}

#[test]
fn the_session_key_is_never_shown() {
    let _one = serial();
    let root = project("key");
    let stderr_path = root.join("stderr.txt");
    let stderr = std::fs::File::create(&stderr_path).unwrap();
    let mut helper = Helper::start("key", &root, Stdio::from(stderr));
    let procs = helper.pids();
    let _reaper = Reaper(procs.clone());
    let hex: String = TEST_KEY.iter().map(|b| format!("{b:02x}")).collect();
    let b64 = base64(&TEST_KEY);
    let forms = [
        hex.clone(),
        hex.to_uppercase(),
        b64.trim_end_matches('=').to_string(),
        b64.trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_"),
    ];
    let found = |text: &str| {
        forms
            .iter()
            .find(|form| text.contains(form.as_str()))
            .cloned()
    };
    // Each child's argv and environment, while it runs.
    for p in &procs {
        for file in ["cmdline", "environ"] {
            let bytes = std::fs::read(format!("/proc/{}/{file}", p.pid)).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert_eq!(found(&text), None, "the key is in child {}'s {file}", p.pid);
        }
    }
    writeln!(helper.child.stdin.as_mut().unwrap(), "go").unwrap();
    let mut answers = vec![helper.line("ANSWER ")];
    for _ in 0..6 {
        answers.push(helper.line("ANSWER "));
    }
    assert!(helper.child.wait().unwrap().success());
    assert_all_gone(
        &procs,
        Duration::from_secs(2),
        "after the helper closed its session",
    );
    for answer in &answers {
        assert_eq!(found(answer), None, "the key is in an answer: {answer}");
    }
    let log: Value = serde_json::from_str(&answers[5]).unwrap();
    assert_eq!(
        log["calls"].as_array().unwrap().len(),
        2,
        "the call log: {log}"
    );
    let stderr = std::fs::read_to_string(&stderr_path).unwrap();
    assert_eq!(found(&stderr), None, "the key is on stderr");
    let files = texts(&root.join(".eucalyptus"));
    assert!(
        files.iter().any(|(_, text)| text.contains("netsim_open")),
        "no audit was written: {files:?}"
    );
    for (path, text) in &files {
        assert_eq!(found(text), None, "the key is in {}", path.display());
    }
}

#[test]
fn a_link_change_moves_the_rtt() {
    let _one = serial();
    let root = project("link");
    let mut server = host(&root, None);
    let opened = call(
        &mut server,
        "netsim_open",
        json!({ "transport": "udp", "clients": 1, "link": { "latency_ms": 10, "jitter_ms": 0 } }),
    )
    .unwrap();
    let _reaper = Reaper(procs(&opened));
    let id = opened["session"].clone();
    let rtt = |server: &mut Registry| {
        call(server, "netsim_stats", json!({ "session": id })).unwrap()["clients"][0]["rtt_ms"]
            .as_f64()
            .unwrap()
    };
    call(
        &mut server,
        "session_step",
        json!({ "session": id, "ticks": 60 }),
    )
    .unwrap();
    let before = rtt(&mut server);
    // 75 ms more each way: 150 ms more round trip.
    call(
        &mut server,
        "netsim_link_set",
        json!({ "session": id, "client": 0, "link": { "latency_ms": 85, "jitter_ms": 0 } }),
    )
    .unwrap();
    call(
        &mut server,
        "session_step",
        json!({ "session": id, "ticks": 180 }),
    )
    .unwrap();
    let after = rtt(&mut server);
    assert!(after - before >= 100.0, "rtt {before} ms then {after} ms");
    call(&mut server, "netsim_close", json!({ "session": id })).unwrap();
}

#[test]
fn the_udp_form_refuses_what_it_cannot_do() {
    let _one = serial();
    let root = project("refuse");
    // The in-process server starts no children.
    let mut in_process = engine_registry(&root, Grants::all()).unwrap();
    let err = call(&mut in_process, "netsim_open", open_args(1)).unwrap_err();
    assert!(err.contains("eucalyptus-mcp serve"), "{err}");

    let mut server = host(&root, None);
    let mut args = open_args(1);
    args["mode"] = "in_process".into();
    let err = call(&mut server, "netsim_open", args).unwrap_err();
    assert!(err.contains("/mode"), "{err}");
    for (field, value) in [
        ("address", json!("0.0.0.0")),
        ("server_port", json!(40000)),
        ("port", json!(40000)),
        ("bind", json!("0.0.0.0:0")),
    ] {
        let mut args = open_args(1);
        args[field] = value;
        let err = call(&mut server, "netsim_open", args).unwrap_err();
        assert!(err.contains(field), "{field}: {err}");
    }
    assert!(
        children_of(std::process::id()).is_empty(),
        "a refused open started a child"
    );

    // One UDP session per server.
    let opened = call(&mut server, "netsim_open", open_args(1)).unwrap();
    let _reaper = Reaper(procs(&opened));
    let err = call(&mut server, "netsim_open", open_args(1)).unwrap_err();
    assert!(err.contains("mcp.netsim_udp_max_sessions"), "{err}");
    call(
        &mut server,
        "netsim_close",
        json!({ "session": opened["session"] }),
    )
    .unwrap();
}
