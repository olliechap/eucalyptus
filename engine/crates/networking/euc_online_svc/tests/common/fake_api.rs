//! A scripted Kubernetes API on loopback for `AgonesFleet` (ONLN-05, ruling R4.3): it answers
//! each request with the next scripted reply and records every request it received.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// One scripted answer.
#[derive(Clone, Debug)]
pub enum Reply {
    /// A status and a JSON body.
    Json(u16, String),
    /// Read the request and never answer, for `hold`.
    Hang(Duration),
}

/// A request as received: its request line and its body.
#[derive(Clone, Debug)]
pub struct Received {
    pub line: String,
    pub body: Vec<u8>,
}

pub struct FakeApi {
    pub addr: SocketAddr,
    pub received: Arc<Mutex<Vec<Received>>>,
}

impl FakeApi {
    /// Answers with `replies` in order, then 500 to anything more.
    pub fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = received.clone();
        thread::spawn(move || {
            let mut replies = replies.into_iter();
            for stream in listener.incoming() {
                let Ok(mut tcp) = stream else { return };
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                let Some(request) = read_request(&mut tcp) else {
                    continue;
                };
                log.lock().unwrap().push(request);
                match replies.next().unwrap_or(Reply::Json(500, "{}".into())) {
                    Reply::Json(status, body) => {
                        let _ = tcp.write_all(
                            format!(
                                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                                 content-length: {}\r\nconnection: close\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        );
                    }
                    Reply::Hang(d) => {
                        thread::spawn(move || {
                            thread::sleep(d);
                            drop(tcp);
                        });
                    }
                }
            }
        });
        Self { addr, received }
    }

    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

fn read_request(tcp: &mut std::net::TcpStream) -> Option<Received> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if tcp.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let length = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    tcp.read_exact(&mut body).ok()?;
    Some(Received {
        line: head.lines().next().unwrap_or_default().to_string(),
        body,
    })
}

/// An `Allocated` reply naming `name` at `ip:port`.
pub fn allocated(name: &str, ip: &str, port: u16) -> Reply {
    Reply::Json(
        201,
        format!(
            r#"{{"kind":"GameServerAllocation","status":{{"state":"Allocated","gameServerName":"{name}","address":"{ip}","ports":[{{"name":"default","port":{port}}}],"nodeName":"n1"}}}}"#
        ),
    )
}

/// A reply in state `state`.
pub fn state(state: &str) -> Reply {
    Reply::Json(201, format!(r#"{{"status":{{"state":"{state}"}}}}"#))
}
