//! Process sessions (MCP-06): a game plugin runs in a child `eucalyptus-session`, a crash
//! ends only its session, a warm child is reused, call logs replay to the same hash, and no
//! child outlives the server.
//!
//! The fixture game crate is built as `crash` together with the child binary, in one cargo
//! command, so both share one build of every dependency (as `euc_script`'s reload test does).
//!
//! Nothing here is left in the system temp dir. The child binary and fixture library go to a
//! folder per test process under `CARGO_TARGET_TMPDIR`, with the binary hard-linked rather than
//! copied where the filesystem allows. A static is never dropped, so each run removes the folders
//! of test processes that are no longer alive, never another live run's. Each test's project
//! folder is removed when the test ends, pass or fail.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use euc_agent_surface::{CallContext, Grants, Registry};
use euc_engine_mcp::{
    engine_registry, process_registry, process_registry_at, replay_calls, replay_grants,
    replay_open, ProcessConfig, MAX_POOL_KEYS,
};
use serde_json::{json, Value};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn target() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace().join("target"))
        .join("debug")
}

/// Held while the fixture library is built and copied out: another test program builds it into
/// the same folder as another version, and `xtask test-jobs` runs both at once (BUILD-51).
fn fixture_lock() -> std::fs::File {
    let lock = std::fs::File::create(target().join("script_fixture_plugin.lock")).unwrap();
    lock.lock().unwrap();
    lock
}

/// The session child binary and the crash fixture library, built once for every test here.
fn built() -> &'static (PathBuf, PathBuf) {
    static BUILT: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let _lock = fixture_lock();
        let status = Command::new(env!("CARGO"))
            .current_dir(workspace())
            .args([
                "build",
                "-q",
                "-p",
                "euc_engine_mcp",
                "--bin",
                "eucalyptus-session",
            ])
            .args(["-p", "script_fixture_plugin", "--lib"])
            .env("EUC_FIXTURE_VERSION", "crash")
            .status()
            .expect("cargo");
        assert!(status.success(), "building the server and fixture failed");
        let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("euc_mcp_process");
        sweep_dead_runs(&base);
        let dir = base.join(std::process::id().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let name = |stem: &str, prefix: &str, suffix: &str| format!("{prefix}{stem}{suffix}");
        let lib = dir.join(name("crash_fixture", "", std::env::consts::DLL_SUFFIX));
        std::fs::copy(
            target().join(name(
                "script_fixture_plugin",
                std::env::consts::DLL_PREFIX,
                std::env::consts::DLL_SUFFIX,
            )),
            &lib,
        )
        .unwrap();
        // The binary is about 140 MB in a debug build: a hard link costs nothing and keeps this
        // build's file even if cargo replaces the original. A copy only across filesystems.
        let exe = dir.join(name("eucalyptus-session", "", std::env::consts::EXE_SUFFIX));
        let built_exe = target().join(name("eucalyptus-session", "", std::env::consts::EXE_SUFFIX));
        if std::fs::hard_link(&built_exe, &exe).is_err() {
            std::fs::copy(&built_exe, &exe).unwrap();
        }
        (exe, lib)
    })
}

/// A test's project folder, removed when the test ends, also when it panics.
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

/// Removes the per-process folders under `base` whose process has exited. A live run's folder is
/// never touched, so concurrent test processes sharing a target dir cannot pull a binary out from
/// under each other. Without `/proc` nothing is swept.
fn sweep_dead_runs(base: &Path) {
    if !Path::new("/proc/self").exists() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if pid != std::process::id() && !Path::new(&format!("/proc/{pid}")).exists() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn project(name: &str) -> Project {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("euc_mcp_process_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("config")).unwrap();
    Project(root)
}

/// Gives a project's networked calls the longest wall budget, so that a loaded machine does not
/// cut a step short at a tick of its own (MCP-44).
fn with_long_calls(root: &Path) {
    std::fs::write(
        root.join("config/engine-mcp.ron"),
        "{ \"mcp.netsim_call_budget_s\": 600 }",
    )
    .unwrap();
}

/// Steps a networked session by all of `ticks`.
fn step_whole(registry: &mut Registry, id: &Value, ticks: u64) {
    let stepped = call(
        registry,
        "session_step",
        json!({ "session": id, "ticks": ticks }),
    )
    .unwrap();
    assert_eq!(
        (
            stepped["ticks_run"].as_u64(),
            stepped["truncated"].as_bool()
        ),
        (Some(ticks), Some(false)),
        "a step was cut short: {stepped}"
    );
}

fn server(root: &Path, pool_size: usize) -> Registry {
    let (exe, _) = built();
    let mut config = ProcessConfig::load(root, exe.clone());
    config.pool_size = pool_size;
    process_registry(root, Grants::all(), config).unwrap()
}

/// The fixture library inside `root`, where a project's plugin has to be.
fn plugin_in(root: &Path) -> PathBuf {
    let (_, lib) = built();
    let inside = root.join(lib.file_name().unwrap());
    if std::fs::hard_link(lib, &inside).is_err() {
        std::fs::copy(lib, &inside).unwrap();
    }
    inside
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, String> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|output| output.value)
        .map_err(|err| err.to_string())
}

fn alive(pid: u64) -> bool {
    // A zombie still has a /proc entry; a reaped or killed child shows as gone or `Z`.
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|stat| !stat.contains(") Z "))
        .unwrap_or(false)
}

#[test]
fn process_session_survives_game_panic() {
    let root = project("panic");
    let lib = plugin_in(&root);
    let mut registry = server(&root, 0);
    let opened = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "plugin": lib.to_str().unwrap() }),
    )
    .unwrap();
    let id = opened["session"].as_str().unwrap().to_string();
    assert!(id.starts_with('p'), "{opened}");
    assert_eq!(opened["plugin"]["name"], "fixture");
    let pid = opened["process"]["pid"].as_u64().unwrap();

    // The fixture seeds three scores on the first tick and adds 1 a tick.
    let stepped = call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 3 }),
    )
    .unwrap();
    assert_eq!(stepped["alive"], 3, "{stepped}");

    // At score 5 the game panics: the session ends, the server answers.
    let crashed = call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 10 }),
    )
    .unwrap_err();
    assert!(crashed.contains("crashed"), "{crashed}");
    assert!(!alive(pid), "the crashed child was reaped");
    let after = call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 1 }),
    )
    .unwrap_err();
    assert!(after.contains("crashed"), "{after}");

    // The server still runs sessions, in process and in a new child.
    let local = call(&mut registry, "session_open", json!({})).unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": local["session"], "ticks": 2 }),
    )
    .unwrap();
    let again = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    assert_ne!(again["session"], opened["session"]);
}

#[test]
fn pool_reuses_warm_process() {
    let root = project("pool");
    let mut registry = server(&root, 1);
    let first = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    assert_eq!(first["process"]["warm"], false, "nothing was warm yet");
    let pid = first["process"]["pid"].clone();
    call(
        &mut registry,
        "session_step",
        json!({ "session": first["session"], "ticks": 5 }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_close",
        json!({ "session": first["session"] }),
    )
    .unwrap();

    let second = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    assert_eq!(second["process"]["warm"], true);
    assert_eq!(
        second["process"]["pid"], pid,
        "the closed session's child is reused"
    );
    assert_ne!(second["session"], first["session"]);
    let status = call(
        &mut registry,
        "session_step",
        json!({ "session": second["session"], "ticks": 1 }),
    )
    .unwrap();
    assert_eq!(
        status["tick"], 1,
        "a reused child starts a fresh world: {status}"
    );

    // A third session while the second is open takes the child the pool started meanwhile.
    let third = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    assert_eq!(third["process"]["warm"], true);
    assert_ne!(third["process"]["pid"], pid);
}

#[test]
fn no_child_outlives_the_server() {
    let root = project("orphans");
    let mut registry = server(&root, 2);
    let mut pids = Vec::new();
    for _ in 0..2 {
        let opened = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
        pids.push(opened["process"]["pid"].as_u64().unwrap());
    }
    // Two open sessions plus a pool of two.
    drop(registry);
    for pid in pids {
        assert!(!alive(pid), "child {pid} outlived the server");
    }
}

#[test]
fn replayed_call_log_gives_same_hash() {
    let root = project("replay");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    let opened = call(&mut registry, "session_open", json!({})).unwrap();
    let id = opened["session"].clone();
    let spawned = call(
        &mut registry,
        "ecs_spawn",
        json!({ "session": id, "components": {
            "Transform": { "translation": [0.0, 10.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] },
            "Velocity": { "linear": [0.0, -2.0, 0.0] }
        }}),
    )
    .unwrap();
    let entity = spawned["entity"].clone();
    call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 7 }),
    )
    .unwrap();
    let until = call(
        &mut registry,
        "session_run_until",
        json!({ "session": id, "max_ticks": 1000, "until": {
            "entity": entity, "component": "Transform", "pointer": "/translation/1", "below": 0.0
        }}),
    )
    .unwrap();
    assert_eq!(until["met"], true, "{until}");
    assert!(until["value"].as_f64().unwrap() < 0.0);
    let snap = call(&mut registry, "session_snapshot", json!({ "session": id })).unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 4 }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_restore",
        json!({ "session": id, "snapshot": snap["snapshot"] }),
    )
    .unwrap();

    let log = call(&mut registry, "session_call_log", json!({ "session": id })).unwrap();
    let tools: Vec<&str> = log["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["tool"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "ecs_spawn",
            "session_step",
            "session_run_until",
            "session_snapshot",
            "session_step",
            "session_restore"
        ]
    );
    assert_eq!(log["calls"][1]["tick"], 0);
    assert_eq!(log["calls"][2]["tick"], 7);

    // A fresh server replays it to the same tick and hash.
    // Bound, so the folder lives until the test ends.
    let fresh_root = project("replay_fresh");
    let mut fresh = engine_registry(&fresh_root, replay_grants(&log)).unwrap();
    let report = replay_calls(&mut fresh, &log, &json!({})).unwrap();
    assert_eq!(report["same_hash"], true, "{report}");
    assert_eq!(report["same_ticks"], true, "{report}");
    assert_eq!(report["hash"], log["hash"]);

    // A log with a call changed does not.
    let mut changed = log.clone();
    changed["calls"][0]["args"]["components"]["Velocity"]["linear"] = json!([0.0, -3.0, 0.0]);
    let report = replay_calls(&mut fresh, &changed, &json!({})).unwrap();
    assert_eq!(report["same_hash"], false, "{report}");
}

#[test]
fn a_process_session_call_log_replays_in_process() {
    let root = project("process_replay");
    let mut registry = server(&root, 0);
    let opened = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    let id = opened["session"].clone();
    call(
        &mut registry,
        "ecs_spawn",
        json!({ "session": id, "components": { "Velocity": { "linear": [1.0, 0.0, 0.0] }, "Transform": { "translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0] } } }),
    )
    .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 30 }),
    )
    .unwrap();
    let log = call(&mut registry, "session_call_log", json!({ "session": id })).unwrap();
    assert_eq!(log["calls"].as_array().unwrap().len(), 2, "{log}");
    // Bound, so the folder lives until the test ends.
    let local_root = project("process_replay_local");
    let mut local = engine_registry(&local_root, Grants::all()).unwrap();
    let report = replay_calls(&mut local, &log, &json!({})).unwrap();
    assert_eq!(report["same_hash"], true, "{report}");
}

#[test]
fn a_plugin_runs_only_in_a_process_session() {
    let root = project("in_process_plugin");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    let err = call(
        &mut registry,
        "session_open",
        json!({ "plugin": "game.so" }),
    )
    .unwrap_err();
    assert!(err.contains("mode"), "{err}");
    let err = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap_err();
    assert!(err.contains("process sessions"), "{err}");

    // A chosen id is never reused for the next automatic one.
    call(&mut registry, "session_open", json!({ "id": "s1" })).unwrap();
    let next = call(&mut registry, "session_open", json!({})).unwrap();
    assert_eq!(next["session"], "s2");
}

/// Gives `root` a transport module whose `net.lag_ms` is a live session setting and whose
/// `net.dev_tokens` is fixed when a session opens.
fn with_session_settings(root: &Path) {
    let dir = root.join("docs/game-engine/modules/networking");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("transport.md"),
        "# Transport\n\n## What to build\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("transport.settings.ron"),
        r#"(
    module: "transport",
    prefixes: ["net."],
    settings: [
        (key: "net.dev_tokens", name: "Dev tokens", help: "Accepts dev connect tokens.", kind: Toggle, default: false, scope: Session, restart: true, phase: 3, live: true, spec: "What to build"),
        (key: "net.lag_ms", name: "Added lag", help: "Delays every packet.", kind: Int(min: 0, max: 500), default: 0, unit: "ms", scope: Session, phase: 3, live: true, spec: "What to build"),
    ],
)"#,
    )
    .unwrap();
}

#[test]
fn a_process_session_receives_its_settings() {
    let root = project("settings");
    with_session_settings(&root);
    let mut registry = server(&root, 0);
    let opened = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "settings": { "net.dev_tokens": true, "net.lag_ms": 40 } }),
    )
    .unwrap();
    let id = opened["session"].clone();
    assert!(id.as_str().unwrap().starts_with('p'), "{opened}");
    assert_eq!(
        opened["settings"]["net.lag_ms"], 40,
        "the child opened with them"
    );

    call(
        &mut registry,
        "session_set",
        json!({ "session": id, "key": "net.lag_ms", "value": 90 }),
    )
    .unwrap();
    let err = call(
        &mut registry,
        "session_set",
        json!({ "session": id, "key": "net.dev_tokens", "value": false }),
    )
    .unwrap_err();
    assert!(err.contains("is fixed when the session opens"), "{err}");
    let got = call(&mut registry, "session_get", json!({ "session": id })).unwrap();
    assert_eq!(
        got["settings"],
        json!({ "net.dev_tokens": true, "net.lag_ms": 90 })
    );

    // A refused key takes no child: the host checks before it starts one.
    let err = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "settings": { "net.missing": 1 } }),
    )
    .unwrap_err();
    assert!(err.contains("no module declares"), "{err}");
    let next = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    assert_eq!(next["process"]["warm"], false);
    assert_eq!(next["settings"], json!({}));
}

#[test]
fn a_networked_session_runs_in_a_child_and_replays_in_process() {
    let root = project("netsim");
    with_long_calls(&root);
    let mut registry = server(&root, 0);
    // No mode: a server that runs process sessions puts a networked one in a child.
    let open = json!({ "clients": 2, "seed": 5, "link": { "latency_ms": 30, "loss_pct": 2 } });
    let opened = call(&mut registry, "netsim_open", open.clone()).unwrap();
    let id = opened["session"].as_str().unwrap().to_string();
    assert!(id.starts_with('p'), "{opened}");
    let pid = opened["process"]["pid"].as_u64().unwrap();
    assert!(alive(pid));
    step_whole(&mut registry, &json!(id), 90);
    call(
        &mut registry,
        "netsim_link_set",
        json!({ "session": id, "client": 0, "link": { "latency_ms": 60 } }),
    )
    .unwrap();
    step_whole(&mut registry, &json!(id), 90);
    let stats = call(&mut registry, "netsim_stats", json!({ "session": id })).unwrap();
    assert_eq!(stats["server"]["connections"], 2, "{stats}");
    let log = call(&mut registry, "session_call_log", json!({ "session": id })).unwrap();
    assert_eq!(log["calls"].as_array().unwrap().len(), 3, "{log}");
    assert_eq!(
        log["open"], open,
        "the log's open arguments are the scene's alone"
    );

    // The count is the server's, across children and this process.
    let second = call(
        &mut registry,
        "netsim_open",
        json!({ "clients": 1, "mode": "in_process" }),
    )
    .unwrap();
    assert_eq!(second["session"], "n1", "{second}");
    let third = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap_err();
    assert!(third.contains("2 networked sessions are open"), "{third}");
    call(&mut registry, "session_close", json!({ "session": "n1" })).unwrap();
    // The order the PR review found (P1): two children, then one asked for in this process.
    // The same count refuses it, by either route.
    let child_two = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap();
    let child_two = child_two["session"].as_str().unwrap().to_string();
    assert!(child_two.starts_with('p'), "{child_two}");
    for mode in ["in_process", "process"] {
        let over = call(
            &mut registry,
            "netsim_open",
            json!({ "clients": 1, "mode": mode }),
        )
        .unwrap_err();
        assert!(
            over.contains("2 networked sessions are open") && over.contains("netsim_close"),
            "{mode}: {over}"
        );
    }
    // netsim_close frees a child's place as session_close does.
    let closed = call(
        &mut registry,
        "netsim_close",
        json!({ "session": child_two }),
    )
    .unwrap();
    assert_eq!(closed["closed"], child_two.as_str(), "{closed}");
    let local = call(
        &mut registry,
        "netsim_open",
        json!({ "clients": 1, "mode": "in_process" }),
    )
    .unwrap();
    call(
        &mut registry,
        "netsim_close",
        json!({ "session": local["session"] }),
    )
    .unwrap();
    call(&mut registry, "session_close", json!({ "session": id })).unwrap();
    let again = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap();
    call(
        &mut registry,
        "session_close",
        json!({ "session": again["session"] }),
    )
    .unwrap();

    // The child's log replays in a plain in-process server to the same hash on every side.
    let local_root = project("netsim_local");
    let mut local = engine_registry(&local_root, replay_grants(&log)).unwrap();
    let report = replay_calls(&mut local, &log, &log["open"]).unwrap();
    assert_eq!(report["same_hash"], true, "{report}");
    assert_eq!(report["same_ticks"], true, "{report}");
}

/// MCP-40: `eucalyptus-mcp replay --plugin` runs a networked session's logged calls in its child
/// in a replay context. Under a project budget of 0 a live step through a child stops at the
/// first check, but the plugin replay of a log made under a budget it stays within runs every logged
/// tick, a reconnect past the first check included, to the same hash on every side.
#[test]
fn a_plugin_replay_runs_every_logged_tick_in_its_child() {
    // The original, in a child under a budget it stays within.
    let root = project("replay_budget_original");
    with_long_calls(&root);
    let mut original = server(&root, 0);
    let opened = call(
        &mut original,
        "netsim_open",
        json!({ "clients": 2, "seed": 3 }),
    )
    .unwrap();
    let id = opened["session"].clone();
    assert!(id.as_str().unwrap().starts_with('p'), "{opened}");
    step_whole(&mut original, &id, 120);
    // A slow link, so the reconnect runs past the first check's 16 ticks.
    call(
        &mut original,
        "netsim_link_set",
        json!({ "session": id, "client": 1, "link": { "latency_ms": 200 } }),
    )
    .unwrap();
    call(
        &mut original,
        "netsim_disconnect",
        json!({ "session": id, "client": 1 }),
    )
    .unwrap();
    step_whole(&mut original, &id, 2400);
    let back = call(
        &mut original,
        "netsim_reconnect",
        json!({ "session": id, "client": 1 }),
    )
    .unwrap();
    assert_eq!(back["connected"], true, "{back}");
    assert!(back["ticks_run"].as_u64().unwrap() > 16, "{back}");
    let log = call(&mut original, "session_call_log", json!({ "session": id })).unwrap();
    call(&mut original, "session_close", json!({ "session": id })).unwrap();

    // A host where every live stepping call crosses the budget, its children too.
    let slow = project("replay_budget_slow");
    std::fs::write(
        slow.join("config/engine-mcp.ron"),
        "{ \"mcp.netsim_call_budget_s\": 0 }",
    )
    .unwrap();
    let mut live = server(&slow, 0);
    let opened = call(&mut live, "netsim_open", json!({ "clients": 2, "seed": 3 })).unwrap();
    assert!(
        opened["session"].as_str().unwrap().starts_with('p'),
        "{opened}"
    );
    let cut = call(
        &mut live,
        "session_step",
        json!({ "session": opened["session"], "ticks": 120 }),
    )
    .unwrap();
    assert_eq!(
        (cut["ticks_run"].as_u64(), cut["truncated"].as_bool()),
        (Some(16), Some(true)),
        "a live call through the child keeps its budget: {cut}"
    );
    call(
        &mut live,
        "session_close",
        json!({ "session": opened["session"] }),
    )
    .unwrap();

    // The replay `eucalyptus-mcp replay --plugin` runs: the log's grants alone, its session in a
    // child, every logged tick to the same hashes.
    let (exe, _) = built();
    let plugin = plugin_in(&slow);
    let open = replay_open(&log, Some(&plugin));
    assert_eq!(open["clients"], 2, "the logged open arguments: {open}");
    assert_eq!(open["mode"], "process", "{open}");
    let mut config = ProcessConfig::load(&slow, exe.clone());
    config.pool_size = 0;
    let mut replaying = process_registry(&slow, replay_grants(&log), config).unwrap();
    let report = replay_calls(&mut replaying, &log, &open).unwrap();
    assert_eq!(report["same_ticks"], true, "{report} {log}");
    assert_eq!(report["same_hash"], true, "{report} {log}");
    assert_eq!(report["tick"], log["tick"]);
}

#[test]
fn process_sessions_share_the_session_cap() {
    let root = project("cap");
    let mut registry = server(&root, 0);
    // Four in this process and four in children fill the eight `session_open` describes.
    let mut process = Vec::new();
    for _ in 0..4 {
        call(&mut registry, "session_open", json!({})).unwrap();
        let opened = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
        process.push(opened["session"].as_str().unwrap().to_string());
    }
    for args in [
        json!({ "mode": "process" }),
        json!({ "mode": "process", "memory_mb": 512 }),
        json!({}),
    ] {
        let full = call(&mut registry, "session_open", args.clone()).unwrap_err();
        assert!(full.contains("8 sessions are open"), "{args}: {full}");
    }
    // Closing either kind makes room for either kind.
    call(
        &mut registry,
        "session_close",
        json!({ "session": process[0] }),
    )
    .unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    let full = call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap_err();
    assert!(full.contains("8 sessions are open"), "{full}");
}

#[test]
fn registries_from_one_config_share_the_child_budget() {
    let root = project("budget");
    let (exe, _) = built();
    let mut config = ProcessConfig::load(&root, exe.clone());
    config.pool_size = 0;
    config.budget = euc_engine_mcp::ChildBudget::new(3);
    // As `serve --http` does for two MCP sessions: two registries from one config.
    let mut first = process_registry(&root, Grants::all(), config.clone()).unwrap();
    let mut second = process_registry(&root, Grants::all(), config.clone()).unwrap();
    let mut opened = Vec::new();
    for which in [0, 0, 1] {
        let registry = if which == 0 { &mut first } else { &mut second };
        let session = call(registry, "session_open", json!({ "mode": "process" })).unwrap();
        opened.push(session["session"].as_str().unwrap().to_string());
    }
    assert_eq!(config.budget.used(), 3);
    let full = call(&mut second, "session_open", json!({ "mode": "process" })).unwrap_err();
    assert!(full.contains("3 session children"), "{full}");
    // In-process sessions take no child, so they still open.
    call(&mut second, "session_open", json!({})).unwrap();
    // A closed session's child gives its place back (a pool of 0 keeps none warm).
    call(&mut first, "session_close", json!({ "session": opened[0] })).unwrap();
    assert_eq!(config.budget.used(), 2);
    call(&mut second, "session_open", json!({ "mode": "process" })).unwrap();
    drop(first);
    drop(second);
    assert_eq!(config.budget.used(), 0, "every child gave its place back");
}

#[test]
fn warm_children_leave_room_for_live_sessions() {
    let root = project("budget_warm");
    let (exe, _) = built();
    let mut config = ProcessConfig::load(&root, exe.clone());
    config.pool_size = 64;
    let mut registry = process_registry(&root, Grants::all(), config.clone()).unwrap();
    call(&mut registry, "session_open", json!({ "mode": "process" })).unwrap();
    let max = euc_engine_mcp::MAX_CHILDREN;
    let used = config.budget.used();
    assert!(
        used < max,
        "{used} of {max}: warm children took every place"
    );
    // Eight live sessions and a UDP session's 33 children always fit.
    assert!(max - used + 1 >= 8 + 33, "{used} of {max}");
}

/// Seconds the test clock runs ahead of the system's.
static AHEAD_S: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn ahead() -> std::time::Instant {
    std::time::Instant::now()
        + std::time::Duration::from_secs(AHEAD_S.load(std::sync::atomic::Ordering::SeqCst))
}

#[test]
fn an_idle_expired_process_session_is_swept() {
    let root = project("sweep");
    let (exe, _) = built();
    let mut config = ProcessConfig::load(&root, exe.clone());
    config.pool_size = 0;
    let mut registry = process_registry_at(&root, Grants::all(), config, ahead).unwrap();
    // A day of wall time: only the test's clock can pass it.
    let opened = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "wall_s": 86_400 }),
    )
    .unwrap();
    let id = opened["session"].as_str().unwrap().to_string();
    let pid = opened["process"]["pid"].as_u64().unwrap();
    let other = call(&mut registry, "session_open", json!({})).unwrap();

    // A call on another session leaves it alone while its time lasts.
    call(
        &mut registry,
        "session_step",
        json!({ "session": other["session"], "ticks": 1 }),
    )
    .unwrap();
    assert!(alive(pid));

    // Its time passes with no call on it. The next call of any kind stops its child.
    AHEAD_S.store(86_401, std::sync::atomic::Ordering::SeqCst);
    call(
        &mut registry,
        "session_step",
        json!({ "session": other["session"], "ticks": 1 }),
    )
    .unwrap();
    assert!(!alive(pid), "the expired session's child still runs");
    let gone = call(
        &mut registry,
        "session_step",
        json!({ "session": id, "ticks": 1 }),
    )
    .unwrap_err();
    assert!(gone.contains("passed its wall time"), "{gone}");
}

#[test]
fn warm_pools_are_capped() {
    let root = project("pools");
    let mut registry = server(&root, 1);
    // One more memory limit than the server keeps pools for, each used once.
    let mut pids = Vec::new();
    for index in 0..=MAX_POOL_KEYS as u64 {
        let memory_mb = 1024 + index;
        let opened = call(
            &mut registry,
            "session_open",
            json!({ "mode": "process", "memory_mb": memory_mb }),
        )
        .unwrap();
        assert_eq!(opened["process"]["warm"], false, "{opened}");
        pids.push(opened["process"]["pid"].as_u64().unwrap());
        call(
            &mut registry,
            "session_close",
            json!({ "session": opened["session"] }),
        )
        .unwrap();
    }
    // The first limit's pool was dropped to make room for the last, and its child stopped.
    assert!(!alive(pids[0]), "the oldest pool's child still runs");
    for pid in &pids[1..] {
        assert!(alive(*pid), "child {pid} of a kept pool was stopped");
    }
    let last = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "memory_mb": 1024 + MAX_POOL_KEYS as u64 }),
    )
    .unwrap();
    assert_eq!(last["process"]["warm"], true, "{last}");
    let first = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "memory_mb": 1024 }),
    )
    .unwrap();
    assert_eq!(first["process"]["warm"], false, "{first}");
}

#[test]
fn a_plugin_outside_the_project_is_refused() {
    let (_, lib) = built();
    let root = project("outside");
    let mut registry = server(&root, 0);
    let inside = plugin_in(&root);
    let name = inside.file_name().unwrap().to_str().unwrap();
    // The same library, by an absolute path and by a path that climbs out of the project.
    let climbing = format!(
        "../{}/{}/{name}",
        lib.parent()
            .unwrap()
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap(),
        lib.parent().unwrap().file_name().unwrap().to_str().unwrap(),
    );
    assert!(root.join(&climbing).is_file(), "{climbing}");
    for path in [lib.to_str().unwrap(), climbing.as_str()] {
        let refused = call(
            &mut registry,
            "session_open",
            json!({ "mode": "process", "plugin": path }),
        )
        .unwrap_err();
        assert!(refused.contains("outside the project folder"), "{refused}");
    }
    let missing = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "plugin": "no_such.so" }),
    )
    .unwrap_err();
    assert!(missing.contains("no plugin library"), "{missing}");
    // Inside the project it loads, by a relative path too.
    let opened = call(
        &mut registry,
        "session_open",
        json!({ "mode": "process", "plugin": name }),
    )
    .unwrap();
    assert_eq!(opened["plugin"]["name"], "fixture", "{opened}");
}

#[test]
fn a_replayed_log_runs_only_session_tools() {
    let root = project("replay_grants");
    // A log that names a tool which changes the project, as a call and as the opening tool.
    let call_log = json!({ "tick": 0, "hash": "0", "calls": [
        { "tick": 0, "tool": "tasks_create", "args": { "title": "Planted by a log" } }
    ]});
    let open_log = json!({ "tick": 0, "hash": "0", "open_tool": "tasks_create", "calls": [] });

    let mut registry = engine_registry(&root, replay_grants(&call_log)).unwrap();
    let refused = replay_calls(&mut registry, &call_log, &json!({})).unwrap_err();
    assert!(refused.contains("call 0 (tasks_create)"), "{refused}");
    // Refused for the permission, not only for the `session` argument its schema does not take
    // (MCP-30): under every grant the same call is refused by its schema instead.
    assert!(
        refused.contains("needs the `") && refused.contains("permission"),
        "{refused}"
    );
    // Whatever the registry grants, only the two opening tools open a replay.
    let mut all = engine_registry(&root, Grants::all()).unwrap();
    let refused =
        replay_calls(&mut all, &open_log, &json!({ "title": "Planted by a log" })).unwrap_err();
    assert!(
        refused.contains("`open_tool` is session_open or netsim_open"),
        "{refused}"
    );

    // The command itself: `eucalyptus-mcp replay` runs neither log's tool.
    for (name, log) in [("call.json", &call_log), ("open.json", &open_log)] {
        let file = root.join(name);
        std::fs::write(&file, log.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-mcp"))
            .arg("replay")
            .arg(&file)
            .arg("--root")
            .arg(&*root)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{name} replayed");
    }
    let tasks = call(&mut all, "tasks_list", json!({})).unwrap();
    assert!(!tasks.to_string().contains("Planted by a log"), "{tasks}");

    // A networked session's log gets the network simulation as well, and nothing more.
    let net = replay_grants(&json!({ "open_tool": "netsim_open" }));
    assert!(net.allows(euc_agent_surface::Permission::NetSimulate));
    let plain = replay_grants(&call_log);
    assert!(!plain.allows(euc_agent_surface::Permission::NetSimulate));
    for granted in [&net, &plain] {
        assert!(!granted
            .iter()
            .any(|permission| permission.changes_project()));
    }
}
