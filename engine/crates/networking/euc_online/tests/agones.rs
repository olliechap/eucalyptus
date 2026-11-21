//! ONLN-05: the dedicated server's Agones agent against a fake SDK sidecar on loopback
//! (reviews/onln05-expansion-review.md, R1.4, R1.5, R3.4, R4.3 and R9).
//!
//! - The calls go in order: the credential check, `Ready` once, health throughout, the game
//!   server watched until it is allocated, the key handed over once, never `Ready` again.
//! - A readable service-account token stops the agent before `Ready`.
//! - A refused sidecar, a malformed game server and a sidecar that never answers each leave the
//!   server's loop ticking; a malformed allocation gives no key and shuts the server down.
//! - An allocated server nobody joins shuts down after its limit; one whose session ends too.
//!
//! The tests drive the agent inline, `driver.drive()` after each poll that leaves a call queued,
//! so the calls and outcomes follow the simulated milliseconds and no test sleeps. That a poll
//! never blocks (R9) is shown by structure: the driver sits inside a call the sidecar holds, on
//! its own thread, while the test thread polls; no assertion reads the time.
#![cfg(not(target_family = "wasm"))]
#![allow(clippy::disallowed_methods)]

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use euc_online::agones::{
    fleet_agent, AgentDriver, AgentError, AgentEvent, FleetAgent, JOIN_KEY_ANNOTATION,
    JOIN_KEY_ID_ANNOTATION, SESSION_ANNOTATION,
};
use euc_online::SessionId;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const SESSION: &str = "0123456789abcdef0011223344556677";

/// What the fake sidecar answers `GET /gameserver` with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Serving {
    Ready,
    Allocated,
    AllocatedBadKey,
    /// Reads the request and keeps the connection without answering until [`Sidecar::release`].
    Hold,
}

/// A guard against a hang only: no assertion compares a time with it.
const HANG: Duration = Duration::from_secs(10);

struct Sidecar {
    port: u16,
    calls: Arc<Mutex<Vec<String>>>,
    serving: Arc<Mutex<Serving>>,
    held: Arc<Mutex<Vec<TcpStream>>>,
}

impl Sidecar {
    fn start(serving: Serving) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let serving = Arc::new(Mutex::new(serving));
        let held = Arc::new(Mutex::new(Vec::new()));
        let (log, state, holding) = (calls.clone(), serving.clone(), held.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut tcp) = stream else { return };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match tcp.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => break,
                    }
                }
                let text = String::from_utf8_lossy(&head).to_string();
                let length = text
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; length];
                let _ = tcp.read_exact(&mut body);
                let line = text.lines().next().unwrap_or_default().to_string();
                let path = line.split(' ').nth(1).unwrap_or_default().to_string();
                log.lock().unwrap().push(path.clone());
                let serving = *state.lock().unwrap();
                if serving == Serving::Hold {
                    holding.lock().unwrap().push(tcp);
                    continue;
                }
                let reply = if path == "/gameserver" {
                    game_server(serving)
                } else {
                    "{}".into()
                };
                let _ = tcp.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                        reply.len()
                    )
                    .as_bytes(),
                );
            }
        });
        Self {
            port,
            calls,
            serving,
            held,
        }
    }

    /// How many requests the sidecar holds unanswered.
    fn holding(&self) -> usize {
        self.held.lock().unwrap().len()
    }

    /// Whether every held request's caller is still connected, waiting for the answer: the
    /// caller closes its end when it gives up.
    fn callers_waiting(&self) -> bool {
        self.held.lock().unwrap().iter().all(|tcp| {
            tcp.set_nonblocking(true).unwrap();
            let waiting =
                matches!(tcp.peek(&mut [0u8; 1]), Err(e) if e.kind() == ErrorKind::WouldBlock);
            tcp.set_nonblocking(false).unwrap();
            waiting
        })
    }

    /// Answers every held request with `{}`.
    fn release(&self) {
        for mut tcp in self.held.lock().unwrap().drain(..) {
            let _ = tcp
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}");
        }
    }

    fn serve(&self, serving: Serving) {
        *self.serving.lock().unwrap() = serving;
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

fn game_server(serving: Serving) -> String {
    let key = if serving == Serving::AllocatedBadKey {
        "NOT-HEX"
    } else {
        KEY
    };
    let state = if serving == Serving::Ready {
        "Ready"
    } else {
        "Allocated"
    };
    format!(
        r#"{{"object_meta":{{"name":"gs-1","annotations":{{"{SESSION_ANNOTATION}":"{SESSION}","{JOIN_KEY_ID_ANNOTATION}":"1","{JOIN_KEY_ANNOTATION}":"{key}"}}}},"status":{{"state":"{state}","address":"10.0.0.1","ports":[{{"name":"game","port":7654}}]}}}}"#
    )
}

/// A path no token is at.
fn no_token() -> PathBuf {
    std::env::temp_dir().join(format!("euc_agones_no_token_{}", std::process::id()))
}

/// Waits, yielding, until `done`; the deadline only guards a hang.
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + HANG;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::yield_now();
    }
}

/// Ticks `agent` with simulated time `step_ms` a tick until `until` says stop or `ticks` pass,
/// making the queued sidecar call inline after each poll, as a `Background` job would between
/// ticks. Returns the events and the simulated time.
fn tick(
    agent: &mut FleetAgent,
    driver: &mut AgentDriver,
    start_ms: u64,
    step_ms: u64,
    ticks: usize,
    mut until: impl FnMut(&AgentEvent) -> bool,
) -> (Vec<AgentEvent>, u64) {
    let mut events = Vec::new();
    let mut now = start_ms;
    for _ in 0..ticks {
        let event = agent.poll(now);
        let stop = until(&event);
        if !matches!(event, AgentEvent::Idle) {
            events.push(event);
        }
        if stop {
            break;
        }
        if agent.wants_drive() {
            driver.drive();
        }
        now += step_ms;
    }
    (events, now)
}

#[test]
fn the_calls_go_in_order_and_ready_is_said_once() {
    let sidecar = Sidecar::start(Serving::Ready);
    let (mut agent, mut driver) = fleet_agent(sidecar.port, &no_token(), 60);
    // Waiting for allocation: Ready once, then health and watches.
    let (events, now) = tick(&mut agent, &mut driver, 0, 100, 60, |_| false);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(agent.public_addr(), None);
    let before = sidecar.calls();
    // Simulated time alone orders them: the check, then `Ready`, health, a watch.
    assert_eq!(
        before[..3],
        ["/ready", "/health", "/gameserver"],
        "{before:?}"
    );
    assert!(before.contains(&"/health".to_string()), "{before:?}");
    assert!(before.contains(&"/gameserver".to_string()), "{before:?}");
    sidecar.serve(Serving::Allocated);
    let (events, now) = tick(&mut agent, &mut driver, now, 100, 200, |e| {
        matches!(e, AgentEvent::Allocated(_))
    });
    match events.as_slice() {
        [AgentEvent::Allocated(key)] => {
            assert_eq!(key.annotation_hex(), KEY);
            assert_eq!(key.key_id(), 1);
            assert_eq!(
                key.session(),
                SessionId(0x0123_4567_89ab_cdef_0011_2233_4455_6677)
            );
            assert!(!format!("{key:?}").contains("0011"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        agent.public_addr(),
        Some(std::net::SocketAddr::from(([10, 0, 0, 1], 7654)))
    );
    agent.admitted();
    // Allocated: health continues, no more watches, never Ready again.
    let seen = sidecar.calls().len();
    let (events, _) = tick(&mut agent, &mut driver, now, 500, 30, |_| false);
    assert!(events.is_empty(), "{events:?}");
    let after = &sidecar.calls()[seen..];
    assert!(after.iter().any(|c| c == "/health"), "{after:?}");
    assert!(!after.iter().any(|c| c == "/gameserver"), "{after:?}");
    assert_eq!(
        sidecar.calls().iter().filter(|c| *c == "/ready").count(),
        1,
        "{:?}",
        sidecar.calls()
    );
}

#[test]
fn a_readable_service_account_token_stops_the_agent_before_ready() {
    let sidecar = Sidecar::start(Serving::Ready);
    let token = std::env::temp_dir().join(format!("euc_agones_token_{}", std::process::id()));
    std::fs::write(&token, b"not a real token").unwrap();
    let (mut agent, mut driver) = fleet_agent(sidecar.port, &token, 60);
    let (events, now) = tick(&mut agent, &mut driver, 0, 100, 100, |e| {
        matches!(e, AgentEvent::Shutdown)
    });
    assert!(
        matches!(
            events.as_slice(),
            [
                AgentEvent::Failed(AgentError::CredentialPresent),
                AgentEvent::Shutdown
            ]
        ),
        "{events:?}"
    );
    // The shutdown call goes out on the next ticks, and `Ready` never does.
    tick(&mut agent, &mut driver, now, 100, 20, |_| false);
    assert_eq!(sidecar.calls(), ["/shutdown"]);
    assert!(
        !sidecar.calls().contains(&"/ready".to_string()),
        "{:?}",
        sidecar.calls()
    );
    let _ = std::fs::remove_file(token);
}

#[test]
fn a_malformed_allocation_gives_no_key_and_shuts_down() {
    let sidecar = Sidecar::start(Serving::AllocatedBadKey);
    let (mut agent, mut driver) = fleet_agent(sidecar.port, &no_token(), 60);
    let (events, now) = tick(&mut agent, &mut driver, 0, 100, 200, |e| {
        matches!(e, AgentEvent::Shutdown)
    });
    assert!(
        matches!(
            events.as_slice(),
            [
                AgentEvent::Failed(AgentError::BadAnnotations),
                AgentEvent::Shutdown
            ]
        ),
        "{events:?}"
    );
    tick(&mut agent, &mut driver, now, 100, 50, |_| false);
    assert_eq!(
        sidecar.calls().last().map(String::as_str),
        Some("/shutdown")
    );
}

#[test]
fn a_refused_sidecar_never_stalls_the_loop() {
    // Nothing listening: every call fails and is tried again; the loop ticks on.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let (mut agent, mut driver) = fleet_agent(port, &no_token(), 60);
    let (events, _) = tick(&mut agent, &mut driver, 0, 100, 100, |_| false);
    assert!(events.is_empty(), "{events:?}");
}

/// Polls the agent `POLLS` times while the driver, on its own thread, sits inside a `/ready`
/// call the sidecar holds. Each poll must return `Idle` and make no call of its own. Returns
/// whether the driver's call was still waiting on the sidecar before and after every poll, which
/// shows no poll waited for it; it is false only if the test thread stalled past the call's
/// deadline, and the caller then runs it again.
fn polls_while_a_call_is_held() -> bool {
    const POLLS: usize = 1_000;
    let sidecar = Sidecar::start(Serving::Hold);
    let (mut agent, mut driver) = fleet_agent(sidecar.port, &no_token(), 60);
    // The credential check runs inline; the next call, `Ready`, goes to the sidecar.
    assert!(matches!(agent.poll(0), AgentEvent::Idle));
    driver.drive();
    assert!(matches!(agent.poll(100), AgentEvent::Idle));
    assert!(agent.wants_drive());
    let job = thread::spawn(move || driver.drive());
    wait_for("the sidecar never held the driver's call", || {
        sidecar.holding() == 1
    });
    let mut now = 200;
    let mut held_throughout = true;
    for _ in 0..POLLS {
        held_throughout &= sidecar.callers_waiting();
        let event = agent.poll(now);
        assert!(matches!(event, AgentEvent::Idle), "{event:?}");
        held_throughout &= sidecar.callers_waiting();
        now += 100;
    }
    if !held_throughout {
        // The call ended first: its deadline passed while this thread was stalled, and the
        // agent may have queued `Ready` again. Nothing below holds then; the caller runs again.
        sidecar.release();
        job.join().unwrap();
        return false;
    }
    // No poll called the sidecar itself, and nothing more was queued while the call ran.
    assert_eq!(sidecar.calls(), ["/ready"]);
    assert_eq!(sidecar.holding(), 1);
    assert!(!agent.wants_drive());
    sidecar.release();
    job.join().unwrap();
    held_throughout
}

#[test]
fn a_poll_never_waits_for_a_held_sidecar_call() {
    let deadline = Instant::now() + HANG;
    while !polls_while_a_call_is_held() {
        assert!(
            Instant::now() < deadline,
            "every run's held call ended before its polls did: a poll waits for the sidecar"
        );
    }
}

#[test]
fn an_allocated_server_nobody_joins_shuts_down() {
    let sidecar = Sidecar::start(Serving::Allocated);
    // The limit: 2 s of simulated time.
    let (mut agent, mut driver) = fleet_agent(sidecar.port, &no_token(), 2);
    let (events, now) = tick(&mut agent, &mut driver, 0, 100, 200, |e| {
        matches!(e, AgentEvent::Allocated(_))
    });
    assert!(matches!(events.as_slice(), [AgentEvent::Allocated(_)]));
    // Before the limit nothing; past it, Shutdown.
    let (events, now) = tick(&mut agent, &mut driver, now, 100, 15, |_| false);
    assert!(events.is_empty(), "{events:?}");
    let (events, now) = tick(&mut agent, &mut driver, now, 100, 20, |e| {
        matches!(e, AgentEvent::Shutdown)
    });
    assert!(
        matches!(events.as_slice(), [AgentEvent::Shutdown]),
        "{events:?}"
    );
    tick(&mut agent, &mut driver, now, 100, 50, |_| false);
    assert_eq!(
        sidecar.calls().last().map(String::as_str),
        Some("/shutdown")
    );
}

#[test]
fn a_joined_server_shuts_down_when_its_session_ends() {
    let sidecar = Sidecar::start(Serving::Allocated);
    let (mut agent, mut driver) = fleet_agent(sidecar.port, &no_token(), 2);
    let (_, now) = tick(&mut agent, &mut driver, 0, 100, 200, |e| {
        matches!(e, AgentEvent::Allocated(_))
    });
    agent.admitted();
    // Past the unjoined limit: a joined server keeps running.
    let (events, now) = tick(&mut agent, &mut driver, now, 100, 40, |_| false);
    assert!(events.is_empty(), "{events:?}");
    agent.session_ended();
    let (events, now) = tick(&mut agent, &mut driver, now, 100, 5, |e| {
        matches!(e, AgentEvent::Shutdown)
    });
    assert!(
        matches!(events.as_slice(), [AgentEvent::Shutdown]),
        "{events:?}"
    );
    tick(&mut agent, &mut driver, now, 100, 50, |_| false);
    let calls = sidecar.calls();
    assert_eq!(calls.last().map(String::as_str), Some("/shutdown"));
    assert_eq!(calls.iter().filter(|c| *c == "/ready").count(), 1);
}
