//! Runs the real `eucalyptus-mcp serve --http` and talks streamable HTTP to it, as a harness
//! does: the stdio reference flow, then the transport's own rules.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

use serde_json::{json, Value};

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Option<Value>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn request(addr: &str, method: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Reply {
    let mut stream = TcpStream::connect(addr).unwrap();
    let body = body.map(Value::to_string).unwrap_or_default();
    let mut head = format!(
        "{method} /mcp HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (key, value) in headers {
        head.push_str(&format!("{key}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Reply {
        status,
        headers,
        body: (!body.is_empty()).then(|| serde_json::from_str(body).unwrap()),
    }
}

/// Starts the server on a free loopback port and returns it with its address.
fn start(root: &std::path::Path, extra: &[&str]) -> (Child, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_eucalyptus-mcp"))
        .args(["serve", "--http", "127.0.0.1:0", "--root"])
        .arg(root)
        .args(extra)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    let addr = loop {
        line.clear();
        assert!(
            stderr.read_line(&mut line).unwrap() > 0,
            "the server stopped"
        );
        if let Some(rest) = line.trim().split("over HTTP at http://").nth(1) {
            break rest.trim_end_matches("/mcp").to_string();
        }
    };
    // Keep draining stderr so the server never blocks on it.
    std::thread::spawn(move || {
        let mut sink = String::new();
        while stderr.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    (child, addr)
}

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("euc_mcp_http_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn a_harness_session_over_http() {
    let root = temp_root("flow");
    let (mut child, addr) = start(&root, &[]);

    let init = request(
        &addr,
        "POST",
        &[],
        Some(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test-harness", "version": "1" }
            }}),
        ),
    );
    assert_eq!(init.status, 200);
    assert_eq!(
        init.body.as_ref().unwrap()["result"]["protocolVersion"],
        "2025-11-25"
    );
    let session = init.header("mcp-session-id").unwrap().to_string();
    assert_eq!(session.len(), 32);
    let headers = [
        ("Mcp-Session-Id", session.as_str()),
        ("MCP-Protocol-Version", "2025-11-25"),
    ];
    let send = |message: Value| request(&addr, "POST", &headers, Some(&message));

    let note = send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    assert_eq!((note.status, note.body.is_none()), (202, true));

    let list = send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .body
        .unwrap();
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
    .body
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
    .body
    .unwrap();
    let text = prompt["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(text.starts_with("Work on Eucalyptus task 1: Try the server"));

    // A second client gets its own session and its own name.
    let other = request(
        &addr,
        "POST",
        &[],
        Some(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "second", "version": "1" }
            }}),
        ),
    );
    let other_id = other.header("mcp-session-id").unwrap().to_string();
    assert_ne!(other_id, session);

    // The transport's rules.
    let ping = json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" });
    assert_eq!(
        request(&addr, "POST", &[], Some(&ping)).status,
        400,
        "no session"
    );
    assert_eq!(
        request(&addr, "POST", &[("Mcp-Session-Id", "nope")], Some(&ping)).status,
        404
    );
    assert_eq!(
        request(
            &addr,
            "POST",
            &[
                ("Mcp-Session-Id", &session),
                ("MCP-Protocol-Version", "1999-01-01")
            ],
            Some(&ping)
        )
        .status,
        400
    );
    assert_eq!(
        request(
            &addr,
            "POST",
            &[
                ("Mcp-Session-Id", &session),
                ("Origin", "http://evil.example")
            ],
            Some(&ping)
        )
        .status,
        403
    );
    let get = request(&addr, "GET", &[("Mcp-Session-Id", &session)], None);
    assert_eq!(get.status, 405);
    assert_eq!(get.header("allow"), Some("POST, DELETE"));
    assert_eq!(
        request(&addr, "DELETE", &[("Mcp-Session-Id", &session)], None).status,
        200
    );
    assert_eq!(
        request(&addr, "POST", &[("Mcp-Session-Id", &session)], Some(&ping)).status,
        404,
        "an ended session is gone"
    );
    assert_eq!(
        request(&addr, "POST", &[("Mcp-Session-Id", &other_id)], Some(&ping)).status,
        200,
        "the other session is untouched"
    );

    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(
        euc_agent_surface::AuditLog::for_project(&root).count(),
        2,
        "tasks_create and the prompt's tasks_get"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn non_loopback_without_token_refused() {
    let root = temp_root("open");
    let mut command = Command::new(env!("CARGO_BIN_EXE_eucalyptus-mcp"));
    command
        .args(["serve", "--http", "0.0.0.0:0", "--root"])
        .arg(&root)
        .stdin(Stdio::null());
    let out = refused_output(command);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("needs a token"), "{stderr}");
    std::fs::remove_dir_all(&root).unwrap();
}

/// Runs `command` to completion, killing it and failing if it has not exited within 30 s: a
/// binary that should refuse to start but serves instead must fail the test, not hang it.
fn refused_output(mut command: std::process::Command) -> std::process::Output {
    use std::io::Read;
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // 600 polls 50 ms apart: about 30 s.
    let mut polls = 0;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        polls += 1;
        if polls > 600 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the binary did not refuse within 30 s; does it serve without a token?");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut stdout)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut stderr)
        .unwrap();
    std::process::Output {
        status,
        stdout,
        stderr,
    }
}
