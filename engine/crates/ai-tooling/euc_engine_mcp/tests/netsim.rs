//! Networked sessions (MCP-10): a server and its clients on a simulated network behind the
//! session tools. Every side connects and plays, link changes show in the stats, a client
//! drops and comes back, the call log replays to the same hash on every side, and what a
//! networked session cannot do is refused by name.

use std::path::{Path, PathBuf};

use euc_agent_surface::{CallContext, Grants, Permission, Registry};
use euc_engine_mcp::{engine_registry, replay_calls, MAX_NET_CLIENTS, MAX_NET_STEP};
use serde_json::{json, Value};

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

fn project(name: &str) -> Project {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("euc_mcp_netsim_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("config")).unwrap();
    // A step cut at the wall budget ends on another tick on every run. A loaded machine can take
    // longer than the default 30 s over the long ones here (MCP-44).
    std::fs::write(
        root.join("config/engine-mcp.ron"),
        "{ \"mcp.netsim_call_budget_s\": 600 }",
    )
    .unwrap();
    Project(root)
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, String> {
    let value = registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|output| output.value)
        .map_err(|err| err.to_string())?;
    // Only a networked session's step has a wall budget and says whether it was cut.
    if tool == "session_step" {
        assert_ne!(value["truncated"], true, "a step was cut short: {value}");
    }
    Ok(value)
}

fn x_of(observed: &Value, pawn: usize) -> f64 {
    observed["pawns"][pawn]["pos"][0].as_f64().unwrap()
}

#[test]
fn every_side_connects_and_plays() {
    let root = project("plays");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    let opened = call(&mut registry, "netsim_open", json!({ "clients": 2 })).unwrap();
    assert_eq!(opened["session"], "n1", "{opened}");
    assert_eq!(
        opened["scene"], "harness:course",
        "the result names the scene"
    );
    assert_eq!(opened["sides"], json!(["server", "client:0", "client:1"]));
    assert_eq!(opened["tick"], 0);
    let stats = call(&mut registry, "netsim_stats", json!({ "session": "n1" })).unwrap();
    for client in stats["clients"].as_array().unwrap() {
        assert_eq!(client["connected"], true, "{client}");
        assert_eq!(client["synced"], true, "{client}");
        assert_eq!(client["owns_pawn"], true, "{client}");
    }
    assert_eq!(stats["server"]["connections"], 2);

    let before = call(&mut registry, "netsim_observe", json!({ "session": "n1" })).unwrap();
    assert_eq!(before["pawns"].as_array().unwrap().len(), 2, "{before}");
    let stepped = call(
        &mut registry,
        "session_step",
        json!({ "session": "n1", "ticks": 180 }),
    )
    .unwrap();
    assert_eq!(stepped["tick"], 180);
    assert_eq!(stepped["ticks_run"], 180);
    assert_eq!(stepped["truncated"], false);
    assert_eq!(stepped["hashes"].as_object().unwrap().len(), 3, "{stepped}");
    // The scripted pawns walked on the server, and each client both predicts its own pawn
    // and sees the other's.
    let after = call(&mut registry, "netsim_observe", json!({ "session": "n1" })).unwrap();
    assert!(
        (x_of(&after, 0) - x_of(&before, 0)).abs() > 0.5,
        "{before} {after}"
    );
    for side in ["client:0", "client:1"] {
        let seen = call(
            &mut registry,
            "netsim_observe",
            json!({ "session": "n1", "side": side }),
        )
        .unwrap();
        let pawns = seen["pawns"].as_array().unwrap();
        assert_eq!(pawns.len(), 2, "{seen}");
        assert_eq!(
            pawns.iter().filter(|p| p["predicted"] == true).count(),
            1,
            "{seen}"
        );
    }
    // The server's tick time is reported and marked as never judged.
    let stats = call(&mut registry, "netsim_stats", json!({ "session": "n1" })).unwrap();
    let tick_time = &stats["server"]["tick_time"];
    assert_eq!(tick_time["judged"], false, "{stats}");
    assert_eq!(tick_time["samples"], 180);
    assert!(stats["clients"][0]["down_bytes"].as_u64().unwrap() > 0);
    assert!(stats["clients"][0]["up_bytes"].as_u64().unwrap() > 0);

    let closed = call(&mut registry, "session_close", json!({ "session": "n1" })).unwrap();
    assert_eq!(closed["open"], json!([]));
    let gone = call(&mut registry, "netsim_stats", json!({ "session": "n1" })).unwrap_err();
    assert!(gone.contains("netsim_open"), "{gone}");
}

#[test]
fn a_link_change_shows_in_the_stats() {
    let root = project("link");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    call(
        &mut registry,
        "netsim_open",
        json!({ "clients": 2, "link": { "latency_ms": 20, "jitter_ms": 0 } }),
    )
    .unwrap();
    let step = |registry: &mut Registry, ticks: u64| {
        call(
            registry,
            "session_step",
            json!({ "session": "n1", "ticks": ticks }),
        )
        .unwrap()
    };
    step(&mut registry, 240);
    let rtt = |registry: &mut Registry, client: usize| {
        call(registry, "netsim_stats", json!({ "session": "n1" })).unwrap()["clients"][client]
            ["rtt_ms"]
            .as_f64()
            .unwrap()
    };
    let (a, b) = (rtt(&mut registry, 0), rtt(&mut registry, 1));
    assert!((35.0..90.0).contains(&a), "about 40 ms and a tick: {a}");
    assert!((35.0..90.0).contains(&b), "{b}");
    // Only client 1's link changes.
    let set = call(
        &mut registry,
        "netsim_link_set",
        json!({ "session": "n1", "client": 1, "link": { "latency_ms": 45, "jitter_ms": 0, "loss_pct": 5 } }),
    )
    .unwrap();
    assert_eq!(set["clients"], json!([1]));
    step(&mut registry, 600);
    let (a, b) = (rtt(&mut registry, 0), rtt(&mut registry, 1));
    assert!((35.0..90.0).contains(&a), "client 0 keeps its link: {a}");
    assert!(
        (105.0..140.0).contains(&b),
        "client 1 has a 90 ms round trip and a tick: {b}"
    );
    let stats = call(&mut registry, "netsim_stats", json!({ "session": "n1" })).unwrap();
    assert_eq!(stats["clients"][1]["link"]["latency_ms"], 45.0);
    assert_eq!(stats["clients"][0]["link"]["latency_ms"], 20.0);
    assert!(
        stats["clients"][1]["loss_pct"].as_f64().unwrap() > 0.5,
        "{stats}"
    );
    // Without `client`, every link changes.
    let set = call(
        &mut registry,
        "netsim_link_set",
        json!({ "session": "n1", "link": { "latency_ms": 5 } }),
    )
    .unwrap();
    assert_eq!(set["clients"], json!([0, 1]));
}

#[test]
fn a_client_drops_and_comes_back() {
    let root = project("drop");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    call(&mut registry, "netsim_open", json!({ "clients": 2 })).unwrap();
    let on = |registry: &mut Registry| {
        let stats = call(registry, "netsim_stats", json!({ "session": "n1" })).unwrap();
        (
            stats["clients"][1]["connected"].as_bool().unwrap(),
            stats["clients"][1]["owns_pawn"].as_bool().unwrap(),
            stats["server"]["connections"].as_u64().unwrap(),
        )
    };
    let args = json!({ "session": "n1", "client": 1 });
    call(&mut registry, "netsim_disconnect", args.clone()).unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "n1", "ticks": 120 }),
    )
    .unwrap();
    assert_eq!(on(&mut registry), (false, false, 1));
    let twice = call(&mut registry, "netsim_disconnect", args.clone()).unwrap_err();
    assert!(twice.contains("not connected"), "{twice}");
    // Long enough that the first token has expired: the client needs a new one.
    call(
        &mut registry,
        "session_step",
        json!({ "session": "n1", "ticks": 2400 }),
    )
    .unwrap();
    let back = call(&mut registry, "netsim_reconnect", args.clone()).unwrap();
    assert!(back["ticks_run"].as_u64().unwrap() > 0, "{back}");
    assert_eq!(on(&mut registry), (true, true, 2));
    let twice = call(&mut registry, "netsim_reconnect", args).unwrap_err();
    assert!(twice.contains("is connected"), "{twice}");
}

/// MCP-36: a reconnect cut short (here by `max_ticks`, the same stop the wall budget takes)
/// leaves the client pending, the next call for it resumes it to connected, and the session ends
/// where a reconnect in one call ends; the call log replays it to the same hash.
#[test]
fn a_reconnect_cut_short_resumes_and_replays() {
    let root = project("reconnect_resume");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    let drop_and_wait = |registry: &mut Registry, id: &str| {
        call(
            registry,
            "netsim_disconnect",
            json!({ "session": id, "client": 1 }),
        )
        .unwrap();
        call(
            registry,
            "session_step",
            json!({ "session": id, "ticks": 2400 }),
        )
        .unwrap();
    };
    // In one call, as before.
    let whole = call(
        &mut registry,
        "netsim_open",
        json!({ "clients": 2, "seed": 5 }),
    )
    .unwrap();
    let whole_id = whole["session"].as_str().unwrap().to_string();
    drop_and_wait(&mut registry, &whole_id);
    let one = call(
        &mut registry,
        "netsim_reconnect",
        json!({ "session": whole_id, "client": 1 }),
    )
    .unwrap();
    assert_eq!(
        (one["connected"].as_bool(), one["truncated"].as_bool()),
        (Some(true), Some(false))
    );
    let total = one["ticks_run"].as_u64().unwrap();
    assert!(total > 3, "{one}");

    // Cut after 3 ticks, then resumed.
    let cut = call(
        &mut registry,
        "netsim_open",
        json!({ "clients": 2, "seed": 5 }),
    )
    .unwrap();
    let id = cut["session"].as_str().unwrap().to_string();
    drop_and_wait(&mut registry, &id);
    let first = call(
        &mut registry,
        "netsim_reconnect",
        json!({ "session": id, "client": 1, "max_ticks": 3 }),
    )
    .unwrap();
    assert_eq!(
        (
            first["ticks_run"].as_u64(),
            first["connected"].as_bool(),
            first["truncated"].as_bool()
        ),
        (Some(3), Some(false), Some(true)),
        "{first}"
    );
    // While it is pending no other reconnect starts.
    let other = call(
        &mut registry,
        "netsim_reconnect",
        json!({ "session": id, "client": 0 }),
    )
    .unwrap_err();
    assert!(other.contains("client 1's reconnect is pending"), "{other}");
    let rest = call(
        &mut registry,
        "netsim_reconnect",
        json!({ "session": id, "client": 1 }),
    )
    .unwrap();
    assert_eq!(
        (rest["connected"].as_bool(), rest["truncated"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        first["ticks_run"].as_u64().unwrap() + rest["ticks_run"].as_u64().unwrap(),
        total
    );
    assert_eq!(rest["tick"], one["tick"]);
    assert_eq!(rest["hashes"], one["hashes"]);
    let stats = call(&mut registry, "netsim_stats", json!({ "session": id })).unwrap();
    assert_eq!(stats["clients"][1]["owns_pawn"], true, "{stats}");

    // The log holds the ticks the first call ran, and replays to the same hash.
    let log = call(&mut registry, "session_call_log", json!({ "session": id })).unwrap();
    let reconnects: Vec<&Value> = log["calls"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["tool"] == "netsim_reconnect")
        .collect();
    assert_eq!(reconnects.len(), 2, "{log}");
    assert_eq!(reconnects[0]["args"]["max_ticks"], 3);
    assert!(reconnects[1]["args"].get("max_ticks").is_none());
    let fresh_root = project("reconnect_resume_fresh");
    let mut fresh = engine_registry(&fresh_root, Grants::all()).unwrap();
    let report = replay_calls(&mut fresh, &log, &log["open"]).unwrap();
    assert_eq!(report["same_hash"], true, "{report} {log}");
    assert_eq!(report["same_ticks"], true, "{report}");
}

/// A session with loss, a link change, a drop and a reconnect: everything the log must hold.
fn busy_session(registry: &mut Registry, seed: u64) -> Value {
    let opened = call(
        registry,
        "netsim_open",
        json!({ "clients": 3, "seed": seed, "link": { "latency_ms": 40, "jitter_ms": 5, "loss_pct": 3, "reorder_pct": 2 } }),
    )
    .unwrap();
    let id = opened["session"].clone();
    let step = |registry: &mut Registry, ticks: u64| {
        call(
            registry,
            "session_step",
            json!({ "session": id, "ticks": ticks }),
        )
        .unwrap();
    };
    step(registry, 90);
    call(
        registry,
        "netsim_link_set",
        json!({ "session": id, "client": 1, "link": { "latency_ms": 120, "loss_pct": 8 } }),
    )
    .unwrap();
    step(registry, 120);
    call(
        registry,
        "netsim_disconnect",
        json!({ "session": id, "client": 2 }),
    )
    .unwrap();
    step(registry, 60);
    call(
        registry,
        "netsim_reconnect",
        json!({ "session": id, "client": 2 }),
    )
    .unwrap();
    call(
        registry,
        "netsim_run_until",
        json!({ "session": id, "player": 0, "axis": "x", "above": 1.0e6, "max_ticks": 45 }),
    )
    .unwrap();
    let log = call(registry, "session_call_log", json!({ "session": id })).unwrap();
    call(registry, "session_close", json!({ "session": id })).unwrap();
    log
}

#[test]
fn the_call_log_replays_to_the_same_hash_on_every_side() {
    let root = project("replay");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    let log = busy_session(&mut registry, 7);
    assert_eq!(log["open_tool"], "netsim_open", "{log}");
    assert_eq!(log["hashes"].as_object().unwrap().len(), 4, "{log}");
    let tools: Vec<&str> = log["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["tool"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "session_step",
            "netsim_link_set",
            "session_step",
            "netsim_disconnect",
            "session_step",
            "netsim_reconnect",
            // netsim_run_until, logged as the step it was.
            "session_step"
        ]
    );
    // A fresh server replays it to the same tick and the same hash on every side.
    let fresh_root = project("replay_fresh");
    let mut fresh = engine_registry(&fresh_root, Grants::all()).unwrap();
    let report = replay_calls(&mut fresh, &log, &log["open"]).unwrap();
    assert_eq!(report["same_hash"], true, "{report} {log}");
    assert_eq!(report["same_ticks"], true, "{report}");
    // The same calls again in this server end at the same place.
    let again = busy_session(&mut registry, 7);
    assert_eq!(again["hashes"], log["hashes"]);
    assert_eq!(again["tick"], log["tick"]);

    // One tick fewer, a call left out, or another seed: a different hash.
    let mut shorter = log.clone();
    shorter["calls"][2]["args"]["ticks"] = json!(119);
    let report = replay_calls(&mut fresh, &shorter, &log["open"]).unwrap();
    assert_eq!(report["same_hash"], false, "{report}");
    let mut without = log.clone();
    without["calls"].as_array_mut().unwrap().remove(1);
    let report = replay_calls(&mut fresh, &without, &log["open"]).unwrap();
    assert_eq!(
        report["same_hash"], false,
        "the link change is state: {report}"
    );
    let mut reseeded = log["open"].clone();
    reseeded["seed"] = json!(8);
    let report = replay_calls(&mut fresh, &log, &reseeded).unwrap();
    assert_eq!(report["same_hash"], false, "the seed is state: {report}");
}

#[test]
fn snapshots_are_refused_with_the_way_out() {
    let root = project("snapshot");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap();
    for (tool, args) in [
        ("session_snapshot", json!({ "session": "n1" })),
        (
            "session_restore",
            json!({ "session": "n1", "snapshot": "n1.1" }),
        ),
    ] {
        let err = call(&mut registry, tool, args).unwrap_err();
        assert!(err.contains("MCP-24"), "{tool}: {err}");
        assert!(err.contains("Replay the call log instead"), "{tool}: {err}");
    }
    // Nothing was logged or changed by the refusals.
    let log = call(
        &mut registry,
        "session_call_log",
        json!({ "session": "n1" }),
    )
    .unwrap();
    assert_eq!(log["calls"], json!([]));
    // The sandbox's world tools do not reach a networked session's worlds.
    let err = call(&mut registry, "ecs_query", json!({ "session": "n1" })).unwrap_err();
    assert!(err.contains("n1"), "{err}");
}

#[test]
fn arguments_are_bounded_and_take_no_address() {
    let root = project("bounds");
    let mut registry = engine_registry(&root, Grants::all()).unwrap();
    let refused = [
        json!({}),
        json!({ "clients": 0 }),
        json!({ "clients": MAX_NET_CLIENTS + 1 }),
        json!({ "clients": 2, "tick_hz": 30 }),
        json!({ "clients": 2, "seed": -1 }),
        json!({ "clients": 2, "scene": "my_game" }),
        json!({ "clients": 2, "link": { "latency_ms": 1001 } }),
        json!({ "clients": 2, "link": { "latency_ms": -1 } }),
        json!({ "clients": 2, "link": { "latency_ms": 10, "jitter_ms": 11 } }),
        json!({ "clients": 2, "link": { "loss_pct": 51 } }),
        json!({ "clients": 2, "link": { "reorder_pct": 51 } }),
        // No tool takes an address, a port or a host.
        json!({ "clients": 2, "address": "127.0.0.1:4000" }),
        json!({ "clients": 2, "port": 4000 }),
        json!({ "clients": 2, "link": { "host": "example.com" } }),
        json!({ "clients": 2, "plugin": "target/debug/libgame.so" }),
        // This server runs no child processes.
        json!({ "clients": 2, "mode": "process" }),
    ];
    for args in refused {
        let err = call(&mut registry, "netsim_open", args.clone());
        assert!(err.is_err(), "{args} opened: {err:?}");
    }
    // Nothing was built or counted for a refused call.
    let first = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap();
    assert_eq!(first["session"], "n1");
    // A small latency lowers the default jitter instead of refusing.
    let second = call(
        &mut registry,
        "netsim_open",
        json!({ "clients": 1, "link": { "latency_ms": 1 } }),
    )
    .unwrap();
    assert_eq!(second["link"]["jitter_ms"], 1.0, "{second}");
    let third = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap_err();
    assert!(third.contains("2 networked sessions are open"), "{third}");
    // An id in use by either kind of session is refused.
    call(&mut registry, "session_close", json!({ "session": "n2" })).unwrap();
    call(&mut registry, "session_open", json!({})).unwrap();
    for id in ["n1", "s1"] {
        let err = call(
            &mut registry,
            "netsim_open",
            json!({ "clients": 1, "id": id }),
        )
        .unwrap_err();
        assert!(err.contains("is open"), "{err}");
    }
    for args in [
        json!({ "session": "n1", "ticks": 0 }),
        json!({ "session": "n1", "ticks": MAX_NET_STEP + 1 }),
    ] {
        assert!(call(&mut registry, "session_step", args).is_err());
    }
    for args in [
        json!({ "session": "n1", "client": 1, "link": {} }),
        json!({ "session": "n1", "link": { "loss_pct": 80 } }),
        json!({ "session": "n1", "link": { "address": "10.0.0.1" } }),
    ] {
        assert!(
            call(&mut registry, "netsim_link_set", args.clone()).is_err(),
            "{args}"
        );
    }
    assert!(call(
        &mut registry,
        "netsim_observe",
        json!({ "session": "n1", "side": "client:1" })
    )
    .is_err());
    let log = call(
        &mut registry,
        "session_call_log",
        json!({ "session": "n1" }),
    )
    .unwrap();
    assert_eq!(log["calls"], json!([]), "a refused call is not logged");
}

#[test]
fn changing_the_network_needs_net_simulate() {
    let root = project("permission");
    // Everything a session user has, without net.simulate.
    let grants = Grants::only(
        Permission::ALL
            .into_iter()
            .filter(|p| *p != Permission::NetSimulate),
    );
    let mut registry = engine_registry(&root, grants).unwrap();
    for (tool, args) in [
        ("netsim_open", json!({ "clients": 1 })),
        ("netsim_link_set", json!({ "session": "n1", "link": {} })),
        ("netsim_disconnect", json!({ "session": "n1", "client": 0 })),
        ("netsim_reconnect", json!({ "session": "n1", "client": 0 })),
        ("netsim_close", json!({ "session": "n1" })),
        (
            "netsim_run_until",
            json!({ "session": "n1", "player": 0, "axis": "x", "above": 1.0, "max_ticks": 1 }),
        ),
    ] {
        let err = call(&mut registry, tool, args).unwrap_err();
        assert!(err.contains("net.simulate"), "{tool}: {err}");
    }
    let tools = registry.allowed_tools();
    let allowed: Vec<&str> = tools.iter().map(|t| t.name).collect();
    assert!(!allowed.contains(&"netsim_open"));
    // Reading is world.read, as for any session.
    assert!(allowed.contains(&"netsim_stats"));
    assert!(allowed.contains(&"netsim_observe"));
}

/// MCP-10 PR review, P2: a caller with `net.simulate` and not `session.manage` can close what
/// it opened, and nothing else.
#[test]
fn net_simulate_alone_opens_and_closes_its_sessions() {
    let root = project("close");
    let mut all = engine_registry(&root, Grants::all()).unwrap();
    let grants = Grants::only([Permission::NetSimulate, Permission::WorldRead]);
    let mut registry = engine_registry(&root, grants).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let opened = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap();
        ids.push(opened["session"].as_str().unwrap().to_string());
    }
    // At the cap, the error names a tool this caller may call.
    let full = call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap_err();
    assert!(full.contains("netsim_close"), "{full}");
    let refused = call(&mut registry, "session_close", json!({ "session": ids[0] })).unwrap_err();
    assert!(refused.contains("session.manage"), "{refused}");
    let closed = call(&mut registry, "netsim_close", json!({ "session": ids[0] })).unwrap();
    assert_eq!(closed["closed"], ids[0].as_str());
    call(&mut registry, "netsim_open", json!({ "clients": 1 })).unwrap();
    // Closed once: a second close finds nothing.
    assert!(call(&mut registry, "netsim_close", json!({ "session": ids[0] })).is_err());
    // It closes only networked sessions: a sandbox session stays open.
    let sandbox = call(&mut all, "session_open", json!({})).unwrap();
    let sandbox = sandbox["session"].as_str().unwrap().to_string();
    let err = call(&mut all, "netsim_close", json!({ "session": sandbox })).unwrap_err();
    assert!(err.contains("netsim_open"), "{err}");
    call(
        &mut all,
        "session_step",
        json!({ "session": sandbox, "ticks": 1 }),
    )
    .unwrap();
    // And an ecs_* call on a networked session says where to look.
    let net = call(&mut all, "netsim_open", json!({ "clients": 1 })).unwrap();
    let err = call(&mut all, "ecs_query", json!({ "session": net["session"] })).unwrap_err();
    assert!(err.contains("netsim_observe"), "{err}");
}
