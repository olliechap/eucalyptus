//! The same typed calls over the three transports give equal results.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use euc_agent_surface::Grants;
use euc_engine_mcp::{serve_registry, HttpAuth, HttpServer, McpServer};
use euc_engine_mcp_client::{args, Client, ClientError, Http, InProcess, Stdio, Transport};
use serde_json::{json, Value};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-mcp-client-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn in_process(root: &Path) -> InProcess {
    InProcess::new(serve_registry(root, Grants::all()).unwrap(), "parity")
}

/// A server on the far end of two pipes, as `eucalyptus-mcp serve` is on a harness's.
fn stdio(root: &Path) -> impl Transport {
    let (from_client, to_server) = std::io::pipe().unwrap();
    let (from_server, to_client) = std::io::pipe().unwrap();
    let registry = serve_registry(root, Grants::all()).unwrap();
    std::thread::spawn(move || {
        let mut server = McpServer::new(registry);
        let mut to_client = to_client;
        for line in BufReader::new(from_client).lines() {
            let Ok(line) = line else { break };
            if let Some(reply) = server.handle_line(&line)
                && writeln!(to_client, "{reply}").is_err()
            {
                break;
            }
        }
    });
    Stdio::connect(to_server, BufReader::new(from_server), "parity").unwrap()
}

/// `eucalyptus-mcp serve --http`'s server on a free loopback port: its address and a client.
fn http(root: &Path) -> (String, Http) {
    let root = root.to_path_buf();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut server = HttpServer::bind("127.0.0.1:0", HttpAuth::Local, move || {
            serve_registry(&root, Grants::all()).map_err(|e| e.to_string())
        })
        .unwrap();
        tx.send(server.local_addr().unwrap().to_string()).unwrap();
        let _ = server.serve();
    });
    let addr = rx.recv().unwrap();
    let client = Http::connect(&addr, "parity").unwrap();
    (addr, client)
}

/// Times differ from run to run; everything else must not.
fn without_times(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(k, _)| !k.ends_with("_ms"))
                .map(|(k, v)| (k, without_times(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_times).collect()),
        other => other,
    }
}

/// A short debugging session through the typed API: discovery, the board, a world.
fn script<T: Transport>(client: &mut Client<T>) -> Vec<Result<Value, String>> {
    let mut out = Vec::new();
    let mut push = |r: Result<Value, ClientError>| {
        out.push(r.map(without_times).map_err(|e| match e {
            ClientError::Tool(message) => message,
            other => panic!("transport failed: {other}"),
        }))
    };
    push(
        client
            .surface()
            .namespaces(&args::SurfaceNamespacesArgs::default()),
    );
    push(client.surface().describe(&args::SurfaceDescribeArgs {
        namespace: "kernel".into(),
    }));
    push(client.tasks().create(&args::TasksCreateArgs {
        title: "Crate falls through the dock".into(),
        ..Default::default()
    }));
    push(client.tasks().get(&args::TasksGetArgs { id: 1 }));
    push(client.tasks().get(&args::TasksGetArgs { id: 99 }));
    push(client.session().open(&args::SessionOpenArgs::default()));
    push(client.ecs().spawn(&args::EcsSpawnArgs {
        session: "s1".into(),
        components: Some(
            json!({ "Name": "crate", "Transform": { "translation": [0.0, 1.0, 0.0] } }),
        ),
    }));
    push(client.kernel().step_ticks(&args::KernelStepTicksArgs {
        session: "s1".into(),
        count: 10,
    }));
    push(client.ecs().query(&args::EcsQueryArgs {
        session: "s1".into(),
        ..Default::default()
    }));
    push(client.kernel().status(&args::KernelStatusArgs {
        session: "s1".into(),
    }));
    push(client.session().close(&args::SessionCloseArgs {
        session: "s1".into(),
    }));
    push(client.call("nope_nothing", json!({})));
    out
}

#[test]
fn the_same_calls_give_the_same_results_over_every_transport() {
    let roots = [scratch("in-process"), scratch("stdio"), scratch("http")];
    let local = script(&mut Client::new(in_process(&roots[0])));
    let piped = script(&mut Client::new(stdio(&roots[1])));
    let remote = script(&mut Client::new(http(&roots[2]).1));
    assert_eq!(local.len(), 12);
    // The script reaches real results and real refusals.
    assert!(local[3].is_ok(), "{:?}", local[3]);
    assert!(local[4].is_err(), "{:?}", local[4]);
    assert!(local[11].as_ref().unwrap_err().contains("nope_nothing"));
    for (i, ((a, b), c)) in local.iter().zip(&piped).zip(&remote).enumerate() {
        assert_eq!(a, b, "call {i}: in process and stdio differ");
        assert_eq!(a, c, "call {i}: in process and HTTP differ");
    }
    for root in roots {
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn a_dropped_http_client_ends_its_session() {
    // The server holds 32 sessions; each dropped client must free its own.
    let root = scratch("http-drop");
    let (addr, _) = http(&root);
    for _ in 0..40 {
        let mut client = Client::new(Http::connect(&addr, "parity").unwrap());
        client
            .surface()
            .namespaces(&args::SurfaceNamespacesArgs::default())
            .unwrap();
    }
    let mut last = Client::new(Http::connect(&addr, "parity").unwrap());
    assert!(last.surface().namespaces(&Default::default()).is_ok());
    let _ = std::fs::remove_dir_all(root);
}
