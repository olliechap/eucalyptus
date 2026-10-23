//! Runs the real `eucalyptus-mcp serve` binary and talks MCP to it over stdio, as a harness does.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

#[test]
fn a_harness_session_over_stdio() {
    let root = std::env::temp_dir().join(format!("euc_mcp_stdio_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_eucalyptus-mcp"))
        .args(["serve", "--root"])
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut send = |message: Value| -> Option<Value> {
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
        message.get("id")?;
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        Some(serde_json::from_str(&line).unwrap())
    };

    let init = send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test-harness", "version": "1" }
    }}))
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
        None
    );

    let list = send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    for expected in [
        "engine_status",
        "asset_preview",
        "session_step",
        "ecs_query",
        "tasks_update",
    ] {
        assert!(names.contains(&expected), "missing {expected} in {names:?}");
    }

    let created = send(
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "tasks_create", "arguments": { "title": "Try the server" }
        }}),
    )
    .unwrap();
    assert_eq!(
        created["result"]["structuredContent"]["created_by"],
        "test-harness"
    );

    let prompt = send(
        json!({ "jsonrpc": "2.0", "id": 4, "method": "prompts/get", "params": {
            "name": "task", "arguments": { "id": "1" }
        }}),
    )
    .unwrap();
    let text = prompt["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(text.starts_with("Work on Eucalyptus task 1: Try the server"));

    drop(send);
    drop(stdin);
    assert!(
        child.wait().unwrap().success(),
        "the server exits when stdin closes"
    );
    // The live segment's header line is not an entry.
    assert_eq!(
        euc_agent_surface::AuditLog::for_project(&root).count(),
        2,
        "tasks_create and the prompt's tasks_get"
    );
    std::fs::remove_dir_all(&root).unwrap();
}
