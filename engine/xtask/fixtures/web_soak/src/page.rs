//! The page's side of the fixture (wasm32 only).

use std::cell::RefCell;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use euc_client::{WebConnect, WebGateway, WebNetConnect};
use euc_gameplay_net::harness::{Client, ClientPart, Setup};
use euc_transport::{ConnectToken, NetClock, NetInstant};
use euc_verify_scenes::link::{link_seed, Link};
use euc_verify_scenes::soak::{self, records::ClientTrack};
use euc_verify_scenes::udp::{self, Role, Start};
use euc_verify_scenes::udp_client::{self, step_client, CatchUp, Settle, PERIOD};
use js_sys::{Function, Reflect};
use serde_json::{json, Value};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

/// The page timer's period: finer than a tick, so a tick starts within 4 ms of its time.
const TIMER_MS: i32 = 4;
/// How long the session may take to open.
const OPEN_DEADLINE_MS: u32 = 20_000;
/// The soak's digest sampling period, in ticks: the fault run flips a sampled tick.
#[cfg(feature = "test-faults")]
const FAULT_EVERY: u64 = euc_verify_scenes::soak::records::DIGEST_SAMPLER.every_ticks;
/// The most clients a start line may name.
const MAX_CLIENTS: u64 = udp::MAX_CLIENTS as u64;

enum Phase {
    Opening {
        connect: WebNetConnect,
        token: ConnectToken,
    },
    Running(Box<Running>),
    Failed,
}

struct Running {
    client: Client,
    track: ClientTrack,
    settle: Settle,
    /// When the next tick is due, in page milliseconds.
    next_ms: f64,
    tick: u64,
    late_ticks: u64,
    skipped_ticks: u64,
    /// A stand-still for the script, applied at the next tick.
    idle: Option<bool>,
}

struct State {
    index: usize,
    setup: Setup,
    frames_per_tick: u32,
    phase: Phase,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn global_set(name: &str, value: &JsValue) {
    let _ = Reflect::set(&js_sys::global(), &name.into(), value);
}

/// Page time in milliseconds (`performance.now()`), or the date's where there is none.
fn now_ms() -> f64 {
    Reflect::get(&js_sys::global(), &"performance".into())
        .ok()
        .and_then(|p| {
            let now: Function = Reflect::get(&p, &"now".into()).ok()?.dyn_into().ok()?;
            now.call0(&p).ok()?.as_f64()
        })
        .unwrap_or_else(js_sys::Date::now)
}

fn log(line: &str) {
    euc_client::console_line(&format!("euc-soak: {line}"));
}

/// The first answer line, as the child reads it: `{"ok": ...}` or `{"error": ...}`.
fn first(answer: &Value) {
    global_set("eucSoakFirst", &answer.to_string().into());
}

fn failed(why: &str) {
    web_sys::console::error_1(&format!("euc-soak: failed: {why}").into());
    first(&json!({ "error": { "code": "failed", "message": why } }));
}

/// The start line in the page's fragment, `#start=<hex of the line>`.
fn page_start() -> Result<Value, String> {
    let hash = web_sys::window()
        .ok_or("no window")?
        .location()
        .hash()
        .map_err(|_| "the page has no URL fragment")?;
    let text = hash
        .strip_prefix("#start=")
        .ok_or("the page's URL has no #start= fragment")?;
    udp::unhex(text)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| "the page's start line does not read".to_string())
}

fn open() -> Result<State, String> {
    let line = page_start()?;
    let start = Start::parse(&line, MAX_CLIENTS)?;
    if start.scene != "soak" {
        return Err("a browser client runs the soak scene only".into());
    }
    let Role::Client {
        index,
        server_port,
        link,
        seed,
    } = start.role.clone()
    else {
        return Err("a browser client's line names a client".into());
    };
    let token = start
        .token_hex()
        .and_then(udp::unhex)
        .and_then(|bytes| udp::token_from_bytes(&bytes))
        .ok_or("a browser client's line carries its connect token")?;
    let link = Link::parse(Some(&link).filter(|l| !l.is_null()), "/link")
        .map_err(|e| format!("the link's {} {}", e.pointer, e.message))?;
    let setup = soak::setup();
    let desc = ClientPart::endpoint_desc(&setup, Some(link.conditioner(link_seed(seed, index))));
    let gateway = WebGateway::from_page()?;
    let server = SocketAddr::from((Ipv4Addr::LOCALHOST, server_port));
    let connect = WebNetConnect::open(&gateway, server, desc, OPEN_DEADLINE_MS)?;
    log(&format!("opening client {index} through {}", gateway.url));
    Ok(State {
        index,
        frames_per_tick: setup.frames_per_tick,
        setup,
        phase: Phase::Opening { connect, token },
    })
}

pub fn start() {
    let state = match open() {
        Ok(state) => state,
        Err(why) => return failed(&why),
    };
    STATE.with(|s| *s.borrow_mut() = Some(state));
    let call = Closure::<dyn FnMut(String) -> String>::new(call);
    global_set("eucSoakCall", call.as_ref());
    call.forget();
    let tick = Closure::<dyn FnMut()>::new(step);
    let set_interval: Function = Reflect::get(&js_sys::global(), &"setInterval".into())
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .expect("the page has setInterval");
    let _ = set_interval.call2(&JsValue::NULL, tick.as_ref(), &TIMER_MS.into());
    // The timer runs for the page's life.
    tick.forget();
}

fn step() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(state) = s.as_mut() else {
            return;
        };
        let phase = std::mem::replace(&mut state.phase, Phase::Failed);
        state.phase = match phase {
            Phase::Opening { mut connect, token } => match connect.poll() {
                WebConnect::Opening => Phase::Opening { connect, token },
                WebConnect::Failed(why) => {
                    failed(&why);
                    Phase::Failed
                }
                WebConnect::Ready(endpoint) => {
                    log(&format!(
                        "open max_datagram={}",
                        connect.max_datagram().unwrap_or(0)
                    ));
                    match ClientPart::build_on(
                        state.index,
                        state.setup,
                        *endpoint,
                        token,
                        NetInstant::now(),
                        NetClock::Wall,
                        false,
                    ) {
                        Ok(client) => {
                            first(&json!({ "ok": {
                                "role": "client",
                                "client": state.index,
                                "build": euc_verify_scenes::BUILD_IDENTITY,
                                "browser": true,
                            }}));
                            Phase::Running(Box::new(Running {
                                client,
                                track: ClientTrack::new(state.index),
                                settle: Settle::default(),
                                next_ms: now_ms(),
                                tick: 0,
                                late_ticks: 0,
                                skipped_ticks: 0,
                                idle: None,
                            }))
                        }
                        Err(why) => {
                            failed(&format!("the client part did not build: {why}"));
                            Phase::Failed
                        }
                    }
                }
            },
            Phase::Running(mut run) => {
                run.step(state.frames_per_tick);
                Phase::Running(run)
            }
            Phase::Failed => Phase::Failed,
        };
    });
}

impl Running {
    /// Runs the ticks now due, as a native client's child does.
    fn step(&mut self, frames_per_tick: u32) {
        let now = now_ms();
        if now < self.next_ms {
            return;
        }
        let behind = Duration::from_secs_f64((now - self.next_ms) / 1000.0);
        let catch_up = CatchUp::of(behind);
        if catch_up.skipped > 0 {
            self.skipped_ticks += catch_up.skipped;
            self.next_ms = now;
        }
        self.late_ticks += catch_up.late;
        if let Some(idle) = self.idle.take() {
            soak::set_idle(idle);
        }
        let due = catch_up.due.max(1);
        step_client(&mut self.client.app, due, frames_per_tick);
        self.track.tick(&self.client);
        udp_client::trim_client(&self.client);
        self.settle.tick(&self.client);
        self.tick += u64::from(due);
        self.next_ms += PERIOD.as_secs_f64() * 1000.0 * f64::from(due);
    }

    fn status(&self) -> Value {
        let hash = self
            .client
            .world
            .lock()
            .ok()
            .and_then(|w| w.state_hash().ok())
            .map(|h| format!("{h:016x}"));
        let mut out = json!({
            "tick": self.tick,
            "hash": hash,
            "late_ticks": self.late_ticks,
            "skipped_ticks": self.skipped_ticks,
        });
        udp_client::client_status(&self.client, self.settle.ready, &mut out);
        out
    }

    /// One call: the record lines and the answer.
    fn call(
        &mut self,
        tool: &str,
        args: &Value,
    ) -> Result<(Vec<Value>, Value), udp_client::CallError> {
        match tool {
            "status" => Ok((Vec::new(), self.status())),
            "soak_idle" => {
                self.idle = Some(args["idle"].as_bool().unwrap_or(true));
                Ok((Vec::new(), json!({ "idle": self.idle })))
            }
            "soak_records" => udp_client::soak_records(&mut self.track, args),
            #[cfg(feature = "test-faults")]
            "soak_begin" => {
                // The fault run: one sampled tick's digest is wrong on this client alone.
                let start = args["script_start"].as_u64().unwrap_or(0);
                let flip = (start + 600).div_ceil(FAULT_EVERY) * FAULT_EVERY;
                euc_replication::faults::set_digest_flip_tick(Some(flip));
                log(&format!("test fault: digest flip at tick {flip}"));
                udp_client::soak_call(&mut self.track, &self.client, tool, args)
                    .map(|value| (Vec::new(), value))
            }
            _ => udp_client::soak_call(&mut self.track, &self.client, tool, args)
                .map(|value| (Vec::new(), value)),
        }
    }
}

/// `globalThis.eucSoakCall(line)`: the record lines and the answer line, one per line.
fn call(line: String) -> String {
    let request: Value = serde_json::from_str(&line).unwrap_or_default();
    let tool = request["tool"].as_str().unwrap_or_default().to_string();
    let result = STATE.with(|s| match s.borrow_mut().as_mut().map(|s| &mut s.phase) {
        Some(Phase::Running(run)) => run.call(&tool, &request["args"]),
        _ => Err(udp_client::CallError {
            pointer: None,
            message: "the browser client is not running".into(),
        }),
    });
    let mut out = String::new();
    let answer = match result {
        Ok((records, value)) => {
            for record in records {
                out.push_str(&json!({ "record": record }).to_string());
                out.push('\n');
            }
            json!({ "ok": value, "images": [] })
        }
        Err(err) => {
            let mut error = json!({ "code": "failed", "message": err.message });
            if let Some(pointer) = err.pointer {
                error["code"] = "invalid_input".into();
                error["pointer"] = pointer.into();
            }
            json!({ "error": error })
        }
    };
    out.push_str(&answer.to_string());
    out
}
