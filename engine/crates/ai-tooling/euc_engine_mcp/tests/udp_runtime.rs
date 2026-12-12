//! MCP-23, PR 2 layering addendum (L7): the C15 cleanup tests against the shared UDP runtime
//! itself (`euc_verify_scenes::udp`), with no MCP tool in between, as the net soak uses it.
//! `tests/netsim_udp.rs` runs the same cases through the `netsim_*` tools.
//!
//! - Dropping a session kills and reaps every child, and so does a panic while one is open.
//! - A failed open (one client killed mid-open) leaves no child.
//! - A host killed with SIGKILL leaves no child within 2 s.
//! - Two sessions draw different keys.
//! - A bare child dropped is killed and reaped (#446 review F3).
//! - A child that floods its stdout unasked, or writes one line over `MAX_LINE_BYTES`, is
//!   killed and reaped by the next call, which names the bound (#465 F1).
//! - A session outside its bounds is refused before any key is drawn or child started (F4).
//!
//! Children are named by pid and start time (`euc_verify_scenes::process::start_time`), so a
//! reused pid never passes. One session at a time in this binary, at most four children each.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use euc_verify_scenes::process::{start_time, still_running, Child, Launcher};
use euc_verify_scenes::udp::{test_hooks, Side, UdpConfig, UdpError, UdpScene, UdpSession};
use serde_json::json;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn project(name: &str) -> Project {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("euc_udp_rt_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("config")).unwrap();
    Project(root)
}

fn launcher(root: &Path) -> Launcher {
    Launcher {
        exe: PathBuf::from(env!("CARGO_BIN_EXE_eucalyptus-session")),
        root: root.to_path_buf(),
        workers: 1,
    }
}

fn config() -> UdpConfig {
    UdpConfig {
        open_budget: Duration::from_secs(30),
        call_wait: Duration::from_secs(30),
        memory_mb: 4096,
        wall_s: 300,
    }
}

fn scene(clients: usize) -> UdpScene {
    UdpScene {
        scene: "course".into(),
        clients,
        link: json!({ "latency_ms": 25, "jitter_ms": 1 }),
        seed: 3,
        web: None,
    }
}

/// A process by pid and start time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Proc {
    pid: u32,
    start: u64,
}

impl Proc {
    fn of(pid: u32) -> Self {
        Self {
            pid,
            start: start_time(pid).expect("a live child"),
        }
    }

    fn alive(&self) -> bool {
        still_running(self.pid, self.start)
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

fn procs(session: &UdpSession) -> Vec<Proc> {
    std::iter::once(session.server_pid())
        .chain(session.client_pids())
        .map(Proc::of)
        .collect()
}

/// `(state, parent pid, start time)` of `pid`.
fn stat(pid: u32) -> Option<(char, u32, u64)> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &text[text.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some((
        fields.first()?.chars().next()?,
        fields.get(1)?.parse().ok()?,
        fields.get(19)?.parse().ok()?,
    ))
}

/// The `eucalyptus-session` children of this process: running ones, or with `zombies` the ones
/// that exited and were never reaped.
fn session_children(zombies: bool) -> Vec<Proc> {
    let me = std::process::id();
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
            && ppid == me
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

#[test]
fn dropping_a_session_kills_every_child() {
    let _one = serial();
    let root = project("drop");
    let mut session = UdpSession::open(&launcher(&root.0), &config(), &scene(2)).unwrap();
    let reaper = Reaper(procs(&session));
    assert_eq!(reaper.0.len(), 3);
    assert!(reaper.0.iter().all(Proc::alive));
    let status = session.ask(Side::Server, "status", &json!({})).unwrap();
    assert_eq!(status["connections"], 2, "{status}");
    drop(session);
    // Killed and reaped before the drop returns.
    assert_all_gone(&reaper.0, Duration::ZERO, "after the drop");
    assert_eq!(session_children(false), []);
    assert_eq!(session_children(true), [], "children left unreaped");
}

#[test]
fn a_panic_with_a_session_open_kills_every_child() {
    let _one = serial();
    let root = project("panic");
    let launcher = launcher(&root.0);
    let (pids_in, pids) = std::sync::mpsc::channel();
    let panicked = std::thread::spawn(move || {
        let session = UdpSession::open(&launcher, &config(), &scene(1)).unwrap();
        pids_in.send(procs(&session)).unwrap();
        panic!("a host thread panics with its session open");
    })
    .join();
    assert!(panicked.is_err());
    let procs = pids.recv().unwrap();
    let _reaper = Reaper(procs.clone());
    assert_all_gone(&procs, Duration::ZERO, "after the panic");
    assert_eq!(session_children(true), [], "children left unreaped");
}

#[test]
fn a_failed_open_leaves_no_child() {
    let _one = serial();
    let root = project("failed");
    // The injected failure: once the server and three clients run, one client is killed before
    // the session can finish opening.
    let killer = std::thread::spawn(move || {
        let by = Instant::now() + Duration::from_secs(30);
        let mut seen: Vec<Proc> = Vec::new();
        while Instant::now() < by {
            for p in session_children(false) {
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
    let err = UdpSession::open(&launcher(&root.0), &config(), &scene(3))
        .err()
        .expect("the open fails");
    let seen = killer.join().unwrap();
    let _reaper = Reaper(seen.clone());
    assert_eq!(seen.len(), 4, "the injected failure did not run: {err}");
    assert!(matches!(err, UdpError::NotStarted(_)), "{err:?}");
    assert_all_gone(&seen, Duration::ZERO, "after a failed open");
    assert_eq!(session_children(false), []);
    assert_eq!(session_children(true), [], "children left unreaped");
}

#[test]
fn two_sessions_draw_different_keys() {
    let _one = serial();
    let root = project("keys");
    let _ = test_hooks::take_session_keys();
    for _ in 0..2 {
        let session = UdpSession::open(&launcher(&root.0), &config(), &scene(1)).unwrap();
        let _reaper = Reaper(procs(&session));
    }
    let keys = test_hooks::take_session_keys();
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0].0, keys[1].0);
}

#[test]
fn dropping_a_child_kills_and_reaps_it() {
    let _one = serial();
    let project = project("drop_child");
    let child = Child::spawn(&launcher(&project.0), None, 4096).expect("a child");
    let proc = Proc::of(child.pid());
    let _reaper = Reaper(vec![proc]);
    assert!(proc.alive());
    drop(child);
    // Reaped, not only killed: a zombie keeps its /proc entry and start time until waited for.
    assert_eq!(
        start_time(proc.pid).filter(|&s| s == proc.start),
        None,
        "not reaped"
    );
}

/// A stand-in child: a shell script that ignores its arguments and runs `body`.
fn stand_in(name: &str, body: &str) -> (PathBuf, Launcher) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("euc_udp_runtime_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("stand-in");
    std::fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = Launcher {
        exe,
        root: dir.clone(),
        workers: 1,
    };
    (dir, launcher)
}

/// #465 F1: the reader bounds what it queues itself, so a child that floods stdout while the
/// host is not reading is stopped by the next call, which names the bound.
fn a_bad_child_is_stopped_by_the_next_call(name: &str, body: &str, bound: &str) {
    let _one = serial();
    let (dir, launcher) = stand_in(name, body);
    let mut child = Child::spawn(&launcher, None, 4096).expect("a child");
    let proc = Proc::of(child.pid());
    let _reaper = Reaper(vec![proc]);
    // The child writes before anyone asks.
    std::thread::sleep(Duration::from_secs(1));
    let err = child
        .call(
            "x",
            &json!({}),
            Instant::now() + Duration::from_secs(10),
            4096,
        )
        .expect_err("the child is stopped");
    assert!(err.contains(bound), "{err}");
    assert_eq!(
        start_time(proc.pid).filter(|&s| s == proc.start),
        None,
        "not killed and reaped"
    );
    drop(child);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_child_flooding_stdout_unasked_is_stopped() {
    a_bad_child_is_stopped_by_the_next_call(
        "flood",
        // 5,000 lines, more than the reader holds unread, then quiet: without the bound the
        // call would read them all and wait out its deadline.
        "yes '{\"x\":1}' | head -n 5000; exec sleep 60",
        "more than 1024 lines or 64 MiB that were not read",
    );
}

#[test]
fn a_child_writing_a_line_over_the_limit_is_stopped() {
    a_bad_child_is_stopped_by_the_next_call(
        "long",
        "head -c 5000000 /dev/zero | tr '\\0' a; echo; exec sleep 60",
        "a line over 4194304 bytes",
    );
}

#[test]
fn a_session_outside_its_bounds_starts_nothing() {
    let _one = serial();
    // No binary at this path: a session that got as far as starting a child would fail with
    // `Spawn`, so `OutOfBounds` shows the check ran first.
    let nowhere = Launcher {
        exe: PathBuf::from("/nonexistent/eucalyptus-session"),
        root: PathBuf::from("/nonexistent"),
        workers: 1,
    };
    let _ = test_hooks::take_session_keys();
    type Change<'a> = &'a dyn Fn(&mut UdpConfig, &mut UdpScene);
    let with = |f: Change| {
        let (mut c, mut s) = (config(), scene(1));
        f(&mut c, &mut s);
        UdpSession::open(&nowhere, &c, &s).err().expect("refused")
    };
    let cases: [(&str, Change); 8] = [
        ("no clients", &|_, s| s.clients = 0),
        ("33 clients", &|_, s| s.clients = 33),
        ("no wall time", &|c, _| c.wall_s = 0),
        ("a wall time over a day", &|c, _| c.wall_s = 86_401),
        ("a wall time near u64::MAX", &|c, _| c.wall_s = u64::MAX),
        ("no open budget", &|c, _| c.open_budget = Duration::ZERO),
        ("no call wait", &|c, _| c.call_wait = Duration::ZERO),
        ("a call wait near Duration::MAX", &|c, _| {
            c.call_wait = Duration::MAX
        }),
    ];
    for (what, f) in cases {
        let err = with(f);
        assert!(matches!(err, UdpError::OutOfBounds(_)), "{what}: {err:?}");
    }
    assert!(
        test_hooks::take_session_keys().is_empty(),
        "a key was drawn"
    );
    // In bounds, the same launcher gets as far as starting a child.
    let err = UdpSession::open(&nowhere, &config(), &scene(32))
        .err()
        .expect("no binary");
    assert!(matches!(err, UdpError::Spawn(_)), "{err:?}");
    let _ = test_hooks::take_session_keys();
}

/// A host for [`a_killed_host_leaves_no_child`], by `EUC_UDP_RT_HELPER`: opens a session,
/// prints its pids and waits to be killed.
#[test]
fn helper_host() {
    let Some(root) = std::env::var_os("EUC_UDP_RT_HELPER") else {
        return;
    };
    let session = UdpSession::open(&launcher(Path::new(&root)), &config(), &scene(2)).unwrap();
    let pids: Vec<u32> = std::iter::once(session.server_pid())
        .chain(session.client_pids())
        .collect();
    println!("PIDS {}", serde_json::to_string(&pids).unwrap());
    std::io::stdout().flush().unwrap();
    std::thread::sleep(Duration::from_secs(600));
}

#[test]
fn a_killed_host_leaves_no_child() {
    let _one = serial();
    let root = project("dead");
    let mut host = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_host", "--nocapture", "--test-threads=1"])
        .env("EUC_UDP_RT_HELPER", &root.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(host.stdout.take().unwrap());
    let pids: Vec<u32> = loop {
        let mut line = String::new();
        assert!(lines.read_line(&mut line).unwrap() > 0, "the helper ended");
        if let Some(at) = line.find("PIDS ") {
            break serde_json::from_str(line[at + 5..].trim()).unwrap();
        }
    };
    let procs: Vec<Proc> = pids.into_iter().map(Proc::of).collect();
    let _reaper = Reaper(procs.clone());
    assert_eq!(procs.len(), 3);
    assert!(procs.iter().all(Proc::alive));
    // SIGKILL: no destructor runs in the host; the children see stdin close.
    host.kill().unwrap();
    host.wait().unwrap();
    assert_all_gone(&procs, Duration::from_secs(2), "after the host was killed");
}
