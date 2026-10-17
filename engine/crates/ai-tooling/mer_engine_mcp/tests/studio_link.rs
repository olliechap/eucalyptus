//! Runs the real `eucalyptus-mcp serve` binary against a stand-in studio in this process, as a
//! harness and a person's studio meet: the studio starts serving, the server tells its client
//! the tools changed, a call goes through the mailbox and back, the person sees the client, and
//! a read-only server refuses the studio's tools.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mer_agent_surface::{Permission, ToolDesc, ToolOutput};
use mer_engine_mcp::studio::HostInfo;
use mer_engine_mcp::{StudioHost, StudioLink};
use serde_json::{json, Value};

struct Server {
    child: Child,
    stdin: ChildStdin,
    lines: std::sync::mpsc::Receiver<Value>,
}

impl Server {
    fn start(root: &Path, read_only: bool) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_eucalyptus-mcp"));
        command.args(["serve", "--root"]).arg(root);
        if read_only {
            command.arg("--read-only");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout: ChildStdout = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut server = Self {
            child,
            stdin,
            lines,
        };
        server.send(json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test-harness", "version": "1" }
        }}));
        server
    }

    /// Sends a request and waits for its reply, skipping notifications.
    fn send(&mut self, message: Value) -> Value {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
        loop {
            let reply = self
                .lines
                .recv_timeout(Duration::from_secs(20))
                .expect("a reply");
            if reply.get("id") == message.get("id") {
                return reply;
            }
        }
    }

    fn call(&mut self, id: u64, tool: &str, args: Value) -> Value {
        self.send(
            json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                "name": tool, "arguments": args
            }}),
        )["result"]
            .clone()
    }

    fn tool_names(&mut self, id: u64) -> Vec<String> {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list" }))["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect()
    }

    /// Waits for `notifications/tools/list_changed`.
    fn wait_for_change(&mut self) {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Ok(line) = self.lines.recv_timeout(Duration::from_millis(100)) {
                if line["method"] == "notifications/tools/list_changed" {
                    return;
                }
            }
        }
        panic!("the server never said its tools changed");
    }

    fn close(mut self) {
        drop(self.stdin);
        assert!(self.child.wait().unwrap().success());
    }
}

fn echo() -> Vec<ToolDesc> {
    vec![ToolDesc::new(
        "editor_cmd_echo",
        "Echo",
        "Says it back.",
        Permission::EditorDrive,
    )
    .input(json!({"type": "object", "properties": {"text": {"type": "string"}}, "additionalProperties": false}))]
}

#[test]
fn a_harness_reaches_a_running_studio_through_the_mailbox() {
    let root = std::env::temp_dir().join(format!("mer_mcp_studio_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let mut server = Server::start(&root, false);
    let mut read_only = Server::start(&root, true);
    let status = server.call(1, "editor_status", json!({}));
    assert_eq!(status["structuredContent"]["studio"], "not_serving");
    assert!(!server
        .tool_names(2)
        .contains(&"editor_cmd_echo".to_string()));

    // The person turns serving on.
    let host = StudioHost::start(
        &root,
        HostInfo {
            person: "Ollie".into(),
            level: Some("sample/main".into()),
            ..HostInfo::default()
        },
        &echo(),
        || {},
    )
    .unwrap();
    server.wait_for_change();
    assert!(server
        .tool_names(3)
        .contains(&"editor_cmd_echo".to_string()));

    let done = Arc::new(AtomicBool::new(false));
    let frames = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut runs = Vec::new();
            while !done.load(Ordering::SeqCst) {
                while let Some(call) = host.next_call() {
                    let ctx = call.context();
                    runs.push((ctx.client.clone(), ctx.run.clone()));
                    let out = ToolOutput::new(json!({"said": call.args["text"]}));
                    host.reply(&call, &Ok(out), Duration::from_micros(10));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            (host, runs)
        })
    };
    let said = server.call(4, "editor_cmd_echo", json!({"text": "hello"}));
    assert_eq!(said["isError"], false, "{said}");
    assert_eq!(said["structuredContent"]["said"], "hello");

    // The read-only server lists none of the studio's tools and refuses them.
    assert!(!read_only
        .tool_names(1)
        .contains(&"editor_cmd_echo".to_string()));
    let refused = read_only.call(2, "editor_cmd_echo", json!({"text": "x"}));
    assert_eq!(refused["isError"], true);
    assert!(refused["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("editor.drive"));
    assert_eq!(
        read_only.call(3, "editor_status", json!({}))["structuredContent"]["read_only"],
        true
    );

    // The person sees both servers connected, by the client's name.
    let link = StudioLink::for_project(&root);
    let until = Instant::now() + Duration::from_secs(10);
    while link.clients().len() < 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    let clients = link.clients();
    assert_eq!(clients.len(), 2, "{clients:?}");
    assert!(clients.iter().all(|client| client.client == "test-harness"));
    assert!(clients.iter().any(|client| client.read_only));

    // The person stops serving: the tools go, and the client is told.
    done.store(true, Ordering::SeqCst);
    let (host, runs) = frames.join().unwrap();
    assert_eq!(runs.len(), 1, "the refused call never reached the studio");
    assert_eq!(runs[0].0, "test-harness");
    assert!(runs[0].1.as_deref().unwrap().starts_with("test-harness-"));
    drop(host);
    server.wait_for_change();
    assert!(!server
        .tool_names(5)
        .contains(&"editor_cmd_echo".to_string()));
    let gone = server.call(6, "editor_cmd_echo", json!({"text": "late"}));
    assert!(gone.is_null(), "an unknown tool is a protocol error");

    server.close();
    read_only.close();
    let audit = std::fs::read_to_string(root.join(".eucalyptus/audit.jsonl")).unwrap();
    let echoes = audit
        .lines()
        .filter(|line| line.contains("editor_cmd_echo"))
        .count();
    assert_eq!(
        echoes, 3,
        "the call, the refusal and the late call are audited once each"
    );
    assert!(audit.contains("\"denied\""), "{audit}");
    std::fs::remove_dir_all(&root).unwrap();
}
