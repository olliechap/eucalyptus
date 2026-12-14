//! The page's side of the fixture (wasm32 only).

use std::cell::RefCell;
use std::net::SocketAddr;
use std::sync::Arc;

use euc_client::{NetClientDesc, NetClientLoop, WebConnect, WebGateway, WebNetConnect};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_kernel::{AppDesc, AppMode};
use euc_netcode::{netcode_channels, InputRequest, NetcodeConfig, Prediction};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode};
use euc_replication::{replication_channels, NetClassDesc, ReplicationConfig, ReplicationRegistry};
use euc_telemetry::{BuildId, EventRegistry, SessionId, TelemetryClient, TelemetrySettings};
use euc_transport::{
    Channel, ChannelLayout, ConnectToken, ConnectTokenPublic, ConnectionId, DisconnectReason,
    Endpoint, EndpointDesc, Key, NetClock, NetInstant, TransportEvents, PRIVATE_TOKEN_BYTES,
};
use js_sys::{Function, Reflect};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

/// The server's (`web_net_server`'s) protocol id.
const PROTOCOL: u64 = 0x4555_435f_4b34_3500;
/// The cluster's fixture server's (`euc_online`'s `fleet_fixture`) protocol id (TRAN-43).
const FLEET_PROTOCOL: u64 = 0x4555_435f_464c_4545;
/// How long fleet mode holds its connection before it closes it.
const FLEET_HOLD_MS: f64 = 2_000.0;
const HZ: u32 = 60;
/// The page timer's period and the frame each step runs.
const FRAME_MS: i32 = 16;
/// How long the session may take to open.
const OPEN_DEADLINE_MS: u32 = 20_000;
/// How long the connection is held before quitting.
const HOLD_MS: f64 = 10_000.0;

fn schema() -> InputSchema {
    InputSchema::new(&["jump"], &[("move_x", 8)]).expect("the schema")
}

fn layout() -> ChannelLayout {
    replication_channels(netcode_channels(ChannelLayout::builder(), &schema()))
        .build()
        .expect("the layout")
}

/// `fleet_fixture`'s one channel (it declares the same); a layout that differs is refused at
/// the handshake, so the run fails loudly.
fn fleet_layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .expect("the fleet layout")
}

fn world() -> Result<(World, Arc<ReplicationRegistry>), String> {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    })
    .with_step_mode(StepMode::External)
    .install(&mut world)
    .map_err(|e| format!("physics: {e}"))?;
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 150.0))
        .map_err(|e| format!("registry: {e}"))?;
    let registry = Arc::new(b.finish(&mut world).map_err(|e| format!("registry: {e}"))?);
    Ok((world, registry))
}

/// The token from `web_net_server`'s bytes (its `encode_token`).
fn decode_token(bytes: &[u8]) -> Option<ConnectToken> {
    let mut at = 0;
    let mut take = |n: usize| {
        let s = bytes.get(at..at + n)?;
        at += n;
        Some(s)
    };
    let u64_at = |s: &[u8]| u64::from_le_bytes(s.try_into().expect("8 bytes"));
    let protocol_id = u64_at(take(8)?);
    let created = u64_at(take(8)?);
    let expires = u64_at(take(8)?);
    let nonce: [u8; 24] = take(24)?.try_into().ok()?;
    let timeout_s = u16::from_le_bytes(take(2)?.try_into().ok()?);
    let c2s = Key(take(32)?.try_into().ok()?);
    let s2c = Key(take(32)?.try_into().ok()?);
    let count = take(1)?[0] as usize;
    let mut server_addrs = Vec::new();
    for _ in 0..count {
        let ip: [u8; 4] = take(4)?.try_into().ok()?;
        let port = u16::from_le_bytes(take(2)?.try_into().ok()?);
        server_addrs.push(SocketAddr::from((ip, port)));
    }
    let sealed: [u8; PRIVATE_TOKEN_BYTES] = take(PRIVATE_TOKEN_BYTES)?.try_into().ok()?;
    if at != bytes.len() {
        return None;
    }
    Some(ConnectToken {
        public: ConnectTokenPublic {
            protocol_id,
            created,
            expires,
            nonce,
            server_addrs,
            timeout_s,
            client_to_server_key: c2s,
            server_to_client_key: s2c,
        },
        private_sealed: Box::new(sealed),
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Which server the page joins: `web_net_server` (`#token=<hex>`), or a cluster's
/// `fleet_fixture` (`#fleet-token=<hex>`, TRAN-43), which is a bare transport endpoint with no
/// clock sync.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Smoke,
    Fleet,
}

/// The mode and the token in the page's fragment.
fn page_token() -> Result<(Mode, ConnectToken), String> {
    let hash = web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .unwrap_or_default();
    let (mode, hex) = if let Some(hex) = hash.strip_prefix("#fleet-token=") {
        (Mode::Fleet, hex)
    } else {
        let hex = hash
            .strip_prefix("#token=")
            .ok_or("the page's URL has no #token= or #fleet-token= fragment")?;
        (Mode::Smoke, hex)
    };
    let token = unhex(hex)
        .and_then(|bytes| decode_token(&bytes))
        .ok_or_else(|| "the page's token does not read".to_string())?;
    Ok((mode, token))
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

fn fail(why: &str) {
    web_sys::console::error_1(&format!("euc: net failed: {why}").into());
}

enum Phase {
    Opening {
        connect: WebNetConnect,
        token: ConnectToken,
        mode: Mode,
    },
    /// Fleet mode: the bare endpoint, connected at `connected` until it is held long enough.
    Fleet {
        endpoint: Box<Endpoint>,
        events: TransportEvents,
        connection: ConnectionId,
        connected_at: Option<f64>,
    },
    Running {
        net: Box<NetClientLoop>,
        connected_at: Option<f64>,
        synced: bool,
        last: f64,
    },
    /// Quit: the session stays open a moment so the server's last datagrams (its goodbyes)
    /// reach the page rather than a closed session, which the gateway would count as dropped.
    Closing {
        net: Box<NetClientLoop>,
        until: f64,
    },
    /// Fleet mode closed its connection: the session stays open a moment so the goodbyes go
    /// out.
    FleetClosing {
        endpoint: Box<Endpoint>,
        until: f64,
    },
    Done,
}

/// How long the session stays open after the quit.
const LINGER_MS: f64 = 1_000.0;

struct State {
    phase: Phase,
    telemetry: TelemetryClient,
    timer: Option<JsValue>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn start() {
    let started = (|| -> Result<State, String> {
        let gateway = WebGateway::from_page()?;
        let (mode, token) = page_token()?;
        let server = *token
            .public
            .server_addrs
            .first()
            .ok_or("the token names no server")?;
        let connect = WebNetConnect::open(
            &gateway,
            server,
            match mode {
                Mode::Smoke => EndpointDesc::client(PROTOCOL, layout()),
                Mode::Fleet => EndpointDesc::client(FLEET_PROTOCOL, fleet_layout()),
            },
            OPEN_DEADLINE_MS,
        )?;
        let telemetry = TelemetryClient::new(
            EventRegistry::engine().map_err(|e| format!("telemetry: {e}"))?,
            TelemetrySettings::default(),
            BuildId(0),
            SessionId(0),
        );
        Ok(State {
            phase: Phase::Opening {
                connect,
                token,
                mode,
            },
            telemetry,
            timer: None,
        })
    })();
    let state = match started {
        Ok(state) => state,
        Err(why) => return fail(&why),
    };
    STATE.with(|s| *s.borrow_mut() = Some(state));
    let tick = Closure::<dyn FnMut()>::new(step);
    let set_interval: Function = Reflect::get(&js_sys::global(), &"setInterval".into())
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .expect("the page has setInterval");
    let timer = set_interval
        .call2(&JsValue::NULL, tick.as_ref(), &FRAME_MS.into())
        .ok();
    // The timer runs for the page's life.
    tick.forget();
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.timer = timer;
        }
    });
}

fn stop_timer(timer: Option<&JsValue>) {
    if let (Some(timer), Ok(clear)) = (
        timer,
        Reflect::get(&js_sys::global(), &"clearInterval".into()),
    ) && let Ok(clear) = clear.dyn_into::<Function>()
    {
        let _ = clear.call1(&JsValue::NULL, timer);
    }
}

fn step() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(state) = s.as_mut() else {
            return;
        };
        let phase = std::mem::replace(&mut state.phase, Phase::Done);
        state.phase = match phase {
            Phase::Opening {
                mut connect,
                token,
                mode,
            } => match connect.poll() {
                WebConnect::Opening => Phase::Opening {
                    connect,
                    token,
                    mode,
                },
                WebConnect::Failed(why) => {
                    fail(&why);
                    Phase::Done
                }
                WebConnect::Ready(endpoint) => {
                    euc_client::console_line(&format!(
                        "euc: net open max_datagram={}",
                        connect.max_datagram().unwrap_or(0)
                    ));
                    if mode == Mode::Fleet {
                        fleet_connect(endpoint, token)
                    } else {
                        match running(*endpoint, token) {
                            Ok(net) => Phase::Running {
                                net: Box::new(net),
                                connected_at: None,
                                synced: false,
                                last: now_ms(),
                            },
                            Err(why) => {
                                fail(&why);
                                Phase::Done
                            }
                        }
                    }
                }
            },
            Phase::Fleet {
                endpoint,
                events,
                connection,
                connected_at,
            } => fleet_step(endpoint, events, connection, connected_at),
            Phase::Running {
                mut net,
                mut connected_at,
                mut synced,
                last,
            } => {
                let now = now_ms();
                let dt = ((now - last) / 1000.0).clamp(0.0, 0.25);
                net.frame(dt, &state.telemetry);
                if connected_at.is_none() && net.is_connected() {
                    euc_client::console_line("euc: net connected");
                    connected_at = Some(now);
                }
                if !synced
                    && connected_at.is_some()
                    && net.netcode().clock_sync().is_some_and(|c| c.is_synced())
                {
                    synced = true;
                    let rtt_us = net
                        .endpoint()
                        .lock()
                        .ok()
                        .and_then(|e| e.connection(net.connection()).map(|c| c.srtt_us()))
                        .unwrap_or(0);
                    euc_client::console_line(&format!("euc: net synced rtt_ms={}", rtt_us / 1000));
                }
                let held = connected_at.is_some_and(|at| now - at >= HOLD_MS);
                let lost = connected_at.is_some() && !net.is_connected();
                if lost {
                    fail("the connection closed before the fixture quit");
                    Phase::Done
                } else if held {
                    match net.quit(&state.telemetry) {
                        Err(e) => {
                            fail(&format!("quit: {e}"));
                            Phase::Done
                        }
                        Ok(_) => Phase::Closing {
                            net,
                            until: now + LINGER_MS,
                        },
                    }
                } else {
                    Phase::Running {
                        net,
                        connected_at,
                        synced,
                        last: now,
                    }
                }
            }
            Phase::Closing { net, until } => {
                if now_ms() < until {
                    // Reads and drops what still arrives; the loop is closed, so nothing is
                    // sent.
                    if let Ok(mut endpoint) = net.endpoint().lock() {
                        let now = euc_transport::NetInstant::now();
                        let mut events = euc_transport::TransportEvents::default();
                        let _ = endpoint.poll(now, &mut events);
                    }
                    Phase::Closing { net, until }
                } else {
                    drop(net);
                    euc_client::console_line("euc: net closed");
                    Phase::Done
                }
            }
            Phase::FleetClosing {
                mut endpoint,
                until,
            } => {
                if now_ms() < until {
                    let now = NetInstant::now();
                    let mut events = TransportEvents::default();
                    let _ = endpoint.flush(now);
                    let _ = endpoint.poll(now, &mut events);
                    Phase::FleetClosing { endpoint, until }
                } else {
                    drop(endpoint);
                    euc_client::console_line("euc: net closed");
                    Phase::Done
                }
            }
            Phase::Done => Phase::Done,
        };
        if matches!(state.phase, Phase::Done) {
            stop_timer(state.timer.take().as_ref());
        }
    });
}

/// Fleet mode's start: connects the bare endpoint with the allocation's token.
fn fleet_connect(mut endpoint: Box<Endpoint>, token: ConnectToken) -> Phase {
    match endpoint.connect(NetInstant::now(), token) {
        Ok(connection) => Phase::Fleet {
            endpoint,
            events: TransportEvents::default(),
            connection,
            connected_at: None,
        },
        Err(e) => {
            fail(&format!("connect: {e}"));
            Phase::Done
        }
    }
}

/// One fleet-mode step: logs `connected` once the fixture admits the page, holds the connection
/// for [`FLEET_HOLD_MS`], then closes it, which ends the fixture's session ("last player
/// left"), and lingers so the goodbye goes out before the session closes.
fn fleet_step(
    mut endpoint: Box<Endpoint>,
    mut events: TransportEvents,
    connection: ConnectionId,
    mut connected_at: Option<f64>,
) -> Phase {
    let now = NetInstant::now();
    let polled = endpoint
        .flush(now)
        .and_then(|()| endpoint.poll(now, &mut events));
    if let Err(e) = polled {
        fail(&format!("transport: {e}"));
        return Phase::Done;
    }
    if let Some((_, reason)) = events.disconnected.first() {
        fail(&format!("the fixture closed the connection: {reason:?}"));
        return Phase::Done;
    }
    if connected_at.is_none() && events.connected.contains(&connection) {
        euc_client::console_line("euc: net connected");
        connected_at = Some(now_ms());
    }
    if connected_at.is_some_and(|at| now_ms() - at >= FLEET_HOLD_MS) {
        endpoint.disconnect(connection, DisconnectReason::Closed);
        let _ = endpoint.flush(NetInstant::now());
        return Phase::FleetClosing {
            endpoint,
            until: now_ms() + LINGER_MS,
        };
    }
    Phase::Fleet {
        endpoint,
        events,
        connection,
        connected_at,
    }
}

fn running(
    endpoint: euc_transport::Endpoint,
    token: ConnectToken,
) -> Result<NetClientLoop, String> {
    let (world, registry) = world()?;
    NetClientLoop::connect(
        NetClientDesc {
            app: AppDesc {
                mode: AppMode::Headless,
                tick_rate: HZ,
                ..AppDesc::default()
            },
            jobs: None,
            endpoint,
            token,
            clock: NetClock::Wall,
            world,
            registry,
            replication: ReplicationConfig::default(),
            prediction: Prediction::new(),
            schema: schema(),
            netcode: NetcodeConfig::default(),
        },
        |_: &InputRequest, _: &mut InputFrame| true,
    )
    .map_err(|e| format!("connect: {e}"))
}
