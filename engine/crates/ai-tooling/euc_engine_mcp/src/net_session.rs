//! Networked sessions (MCP-10): one server and N clients on a loopback network, each client
//! behind its own link conditioner, stepped together on one simulated clock.
//!
//! The scene is `euc_gameplay_net`'s harness (`tools`): the production transport, replication,
//! netcode and gameplay-net plugins, with nothing shortened. Every endpoint runs in this
//! process on `LoopbackNet`, which opens no socket, so a networked session is a pure function
//! of its open arguments and its calls: it replays from its call log to the same state hash on
//! every side. No tool takes an address, a port or a host name. Real processes over UDP are a
//! second form of the same session (MCP-23).
//!
//! `netsim_open` opens one (it needs `net.simulate`, which `session_open` cannot ask for) and
//! `netsim_close` closes one under the same permission;
//! `session_step`, `session_call_log` and `session_close` work on it as on any session, and
//! the other `netsim_*` tools read both ends and change the links. A snapshot
//! has no form here (transport and reliability state, the conditioners' queues), so
//! `session_snapshot` and `session_restore` are refused: replay the call log instead.

use std::collections::BTreeMap;
use std::sync::PoisonError;
use std::time::Instant;

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Entity, With, World};
use euc_gameplay_net::harness::{self, Client, Scene, Setup, DT};
use euc_gameplay_net::NetPawn;
use euc_netcode::{InterpolationClock, Predicted};
use euc_transport::{DisconnectReason, JitterModel, LinkModel, LossModel, NetConditioner};
use serde_json::{json, Value};

use crate::sessions::{lock, session_arg, state_hash, RecordedCall, Sessions, SharedSessions};

/// Networked sessions open at once on one server.
pub const MAX_NET_SESSIONS: usize = 2;
/// The most clients one networked session holds.
pub const MAX_NET_CLIENTS: u64 = 32;
/// The most ticks one call steps a networked session.
pub const MAX_NET_STEP: u64 = 36_000;
/// Wall time one live stepping call may take before it stops and says `truncated`, where the
/// project does not set `mcp.netsim_call_budget_s` (MCP-40), whose default it is.
/// It bounds how long a call holds the server's thread; it never changes what a tick computes.
pub const NET_CALL_BUDGET_S: f64 = 30.0;
/// The `netsim_open` arguments that say where and under which limits a session runs, not what
/// it runs: a call log's `open` leaves them out, and a replay opens without them (MCP-40).
pub(crate) const HOST_OPEN_ARGS: [&str; 4] = ["mode", "id", "memory_mb", "wall_s"];
/// The [`CallContext`] client `replay_calls` runs every logged call as: a label for logs alone.
/// What a replay may do follows [`CallContext::is_replay`], which no client can set, and an MCP
/// client may not take this name.
pub(crate) const REPLAY_CLIENT: &str = "replay";
/// The follow-up work package for snapshots of networked sessions.
pub const SNAPSHOT_WP: &str = "MCP-24";

/// One client's link, as `netsim_open` and `netsim_link_set` take it: numbers only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkArgs {
    /// Latency each way; the round trip is about twice this.
    pub latency_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub reorder_pct: f32,
}

impl Default for LinkArgs {
    fn default() -> Self {
        Self {
            latency_ms: 30.0,
            jitter_ms: 2.0,
            loss_pct: 0.0,
            reorder_pct: 0.0,
        }
    }
}

impl LinkArgs {
    /// Reads and bounds a link object at `pointer`. Nothing is built from a refused link.
    pub(crate) fn parse(value: Option<&Value>, pointer: &str) -> Result<Self, ToolError> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let default = Self::default();
        let number = |key: &str, default: f32, max: f64| -> Result<f32, ToolError> {
            match value.get(key) {
                None => Ok(default),
                Some(v) => match v.as_f64() {
                    Some(n) if n.is_finite() && (0.0..=max).contains(&n) => Ok(n as f32),
                    _ => Err(ToolError::invalid(
                        format!("{pointer}/{key}"),
                        format!("must be a number from 0 to {max}"),
                    )),
                },
            }
        };
        let link = Self {
            latency_ms: number("latency_ms", default.latency_ms, 1000.0)?,
            jitter_ms: number("jitter_ms", default.jitter_ms, 1000.0)?,
            loss_pct: number("loss_pct", default.loss_pct, 50.0)?,
            reorder_pct: number("reorder_pct", default.reorder_pct, 50.0)?,
        };
        // A default jitter above a small latency is lowered; a stated one is refused.
        if link.jitter_ms > link.latency_ms {
            if value.get("jitter_ms").is_some() {
                return Err(ToolError::invalid(
                    format!("{pointer}/jitter_ms"),
                    "must not be above latency_ms",
                ));
            }
            return Ok(Self {
                jitter_ms: link.latency_ms,
                ..link
            });
        }
        Ok(link)
    }

    pub(crate) fn conditioner(&self, seed: u64) -> NetConditioner {
        NetConditioner::symmetric(
            LinkModel {
                latency_ms: self.latency_ms,
                jitter: if self.jitter_ms > 0.0 {
                    JitterModel::Normal {
                        sigma_ms: self.jitter_ms,
                    }
                } else {
                    JitterModel::None
                },
                loss: if self.loss_pct > 0.0 {
                    LossModel::Random {
                        p: self.loss_pct / 100.0,
                    }
                } else {
                    LossModel::None
                },
                reorder_p: self.reorder_pct / 100.0,
                ..LinkModel::default()
            },
            seed,
        )
    }

    pub(crate) fn json(&self) -> Value {
        json!({
            "latency_ms": self.latency_ms,
            "jitter_ms": self.jitter_ms,
            "loss_pct": self.loss_pct,
            "reorder_pct": self.reorder_pct,
        })
    }
}

/// Client `i`'s conditioner seed: the session's seed and the client, mixed (SplitMix64's
/// finaliser), so no two links share a stream.
pub(crate) fn link_seed(seed: u64, client: usize) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(client as u64 + 1));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Which world of a networked session a read is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Server,
    Client(usize),
}

impl Side {
    pub(crate) fn parse(text: Option<&str>, clients: usize) -> Result<Self, ToolError> {
        let bad = || {
            ToolError::invalid(
                "/side",
                format!(
                    "must be `server` or `client:<i>` with i from 0 to {}",
                    clients - 1
                ),
            )
        };
        match text {
            None | Some("server") => Ok(Side::Server),
            Some(text) => {
                let i: usize = text
                    .strip_prefix("client:")
                    .and_then(|i| i.parse().ok())
                    .ok_or_else(bad)?;
                if i >= clients {
                    return Err(bad());
                }
                Ok(Side::Client(i))
            }
        }
    }

    fn name(self) -> String {
        match self {
            Side::Server => "server".into(),
            Side::Client(i) => format!("client:{i}"),
        }
    }
}

/// The server's own tick times: the server `App`'s frame only, never the clients' frames that
/// share this process. Wall time on the host's cores; reported, never judged or fed back.
#[derive(Clone, Debug, Default)]
struct TickTimes {
    /// The newest samples, in microseconds, in a ring.
    us: Vec<u32>,
    next: usize,
}

const TICK_SAMPLES: usize = 3600;

impl TickTimes {
    fn push(&mut self, us: u32) {
        if self.us.len() < TICK_SAMPLES {
            self.us.push(us);
        } else {
            self.us[self.next] = us;
        }
        self.next = (self.next + 1) % TICK_SAMPLES;
    }

    fn percentiles(&self) -> Value {
        if self.us.is_empty() {
            return Value::Null;
        }
        let mut sorted = self.us.clone();
        sorted.sort_unstable();
        let at = |p: usize| sorted[((sorted.len() * p).div_ceil(100)).clamp(1, sorted.len()) - 1];
        json!({
            "p50_us": at(50), "p95_us": at(95), "p99_us": at(99),
            "samples": sorted.len(),
            "judged": false,
            "note": "the server App's frame only; wall time on this host's shared cores",
        })
    }
}

pub(crate) struct NetSession {
    scene: Scene,
    scene_name: &'static str,
    /// The `netsim_open` arguments, as replay needs them.
    open: Value,
    seed: u64,
    links: Vec<LinkArgs>,
    /// Whether each client is meant to be connected (`netsim_disconnect` clears it).
    connected: Vec<bool>,
    /// Ticks stepped since the session opened.
    tick: u64,
    /// The server's simulated tick when the session opened.
    t0: u64,
    log: Vec<RecordedCall>,
    tick_times: TickTimes,
    /// Reconnects so far, so each one's token is new.
    reconnects: u64,
    /// A reconnect the wall budget cut short, which the next `netsim_reconnect` for that client
    /// resumes (MCP-36).
    pending: Option<PendingReconnect>,
}

/// Ticks a reconnect waits for the server to know the client, then again for its pawn.
const RECONNECT_PHASE_TICKS: u64 = 600;

/// A reconnect under way: the client's connect is sent, and the session steps until the server
/// knows it, then until it predicts its pawn again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingReconnect {
    client: usize,
    /// Whether the server knows the client and its pawn is handed back.
    owned: bool,
    /// Ticks spent in the current phase, against [`RECONNECT_PHASE_TICKS`].
    phase_ticks: u64,
}

/// How far a `netsim_reconnect` call got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReconnectRun {
    ticks: u64,
    done: bool,
}

pub(crate) fn poisoned<T>(result: Result<T, PoisonError<T>>) -> T {
    result.unwrap_or_else(PoisonError::into_inner)
}

impl NetSession {
    fn clients(&self) -> usize {
        self.scene.clients.len()
    }

    /// One tick of the whole scene: the server's frame, timed, then each client's.
    fn frame(&mut self) {
        // Wall time for the report only; nothing in the scene reads it.
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        self.scene.server.step_frames(1, DT);
        let us = started.elapsed().as_micros();
        self.tick_times.push(u32::try_from(us).unwrap_or(u32::MAX));
        let n = self.scene.frames_per_tick.max(1);
        for client in &mut self.scene.clients {
            for _ in 0..n {
                client.app.step_frames(1, DT / f64::from(n));
            }
        }
        self.scene.frames_run += 1;
        self.tick += 1;
    }

    /// Steps up to `ticks`, stopping early at the wall budget. Returns the ticks run.
    fn step(&mut self, ticks: u64, budget_s: f64) -> u64 {
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        let mut ran = 0;
        while ran < ticks {
            self.frame();
            ran += 1;
            if ran % 16 == 0 && started.elapsed().as_secs_f64() >= budget_s {
                break;
            }
        }
        ran
    }

    fn with_world<R>(&self, side: Side, f: impl FnOnce(&mut World) -> R) -> R {
        match side {
            Side::Server => {
                let mut world = poisoned(self.scene.server_world.lock());
                f(&mut world)
            }
            Side::Client(i) => {
                let mut world = poisoned(self.scene.clients[i].world.lock());
                f(&mut world)
            }
        }
    }

    fn hash(&self, side: Side) -> Result<String, ToolError> {
        self.with_world(side, |world| state_hash(world))
    }

    /// Every side's state hash: `server`, then each client.
    fn hashes(&self) -> Result<Value, ToolError> {
        let mut out = serde_json::Map::new();
        out.insert("server".into(), self.hash(Side::Server)?.into());
        for i in 0..self.clients() {
            out.insert(format!("client:{i}"), self.hash(Side::Client(i))?.into());
        }
        Ok(Value::Object(out))
    }

    fn status(&self, id: &str) -> Result<Value, ToolError> {
        Ok(json!({
            "session": id,
            "tick": self.tick,
            "server_tick": harness::server_tick(&self.scene),
            "hashes": self.hashes()?,
        }))
    }

    fn record(&mut self, tool: &str, args: Value) {
        self.log.push(RecordedCall {
            tick: self.tick,
            tool: tool.to_string(),
            args,
        });
    }

    /// The pawn `player` (a client index) on `side`: the server's own, or the one that client
    /// predicts. A client's view of another player's pawn has no stable name here.
    fn pawn(&self, side: Side, player: usize) -> Option<Entity> {
        match side {
            Side::Server => self.scene.pawns.get(player).copied(),
            Side::Client(i) if i == player => self.scene.own_pawn(i),
            Side::Client(_) => None,
        }
    }

    fn pawn_axis(&self, side: Side, player: usize, axis: usize) -> Option<f64> {
        let pawn = self.pawn(side, player)?;
        self.with_world(side, |world| axis_of(world, pawn, axis))
    }

    fn set_link(&mut self, client: usize, link: LinkArgs) -> Result<(), ToolError> {
        // The link keeps its random stream; only its model changes.
        let seed = link_seed(self.seed, client);
        let set = poisoned(self.scene.clients[client]._endpoint.lock())
            .set_conditioner(&link.conditioner(seed));
        if !set {
            return Err(ToolError::failed(format!(
                "client {client} has no conditioner in its path"
            )));
        }
        self.links[client] = link;
        Ok(())
    }

    fn stats(&self, id: &str) -> Value {
        let clients: Vec<Value> = (0..self.clients())
            .map(|i| client_row(&self.scene.clients[i], i, &self.links[i]))
            .collect();
        let server = {
            let endpoint = poisoned(self.scene.server_endpoint.lock());
            let (mut up, mut down, mut connections) = (0u64, 0u64, 0u64);
            for c in endpoint.connections().filter(|c| c.is_connected()) {
                up += u64::from(c.stats().send_bytes_per_sec);
                down += u64::from(c.stats().recv_bytes_per_sec);
                connections += 1;
            }
            json!({
                "connections": connections,
                "up_bytes_per_s": up,
                "down_bytes_per_s": down,
                "tick_time": self.tick_times.percentiles(),
            })
        };
        json!({
            "session": id,
            "scene": self.scene_name,
            "tick": self.tick,
            "server_tick": harness::server_tick(&self.scene),
            "server": server,
            "clients": clients,
        })
    }

    fn observe(&self, id: &str, side: Side) -> Result<Value, ToolError> {
        let pawns = self.with_world(side, pawn_rows);
        Ok(json!({
            "session": id,
            "side": side.name(),
            "tick": self.tick,
            "pawns": pawns,
            "hash": self.hash(side)?,
        }))
    }

    fn disconnect(&mut self, client: usize) -> Result<(), ToolError> {
        let mut endpoint = poisoned(self.scene.clients[client]._endpoint.lock());
        let ids: Vec<_> = endpoint.connections().map(|c| c.id()).collect();
        if ids.is_empty() || !self.connected[client] {
            return Err(ToolError::failed(format!(
                "client {client} is not connected"
            )));
        }
        for id in ids {
            endpoint.disconnect(id, DisconnectReason::Closed);
        }
        self.connected[client] = false;
        Ok(())
    }

    /// Connects `client` again with a fresh token and steps until the server knows it, then
    /// gives it its pawn back. The steps are part of the call, so a replay takes them too.
    ///
    /// It steps at most `max_ticks` this call, and checks `budget_s` of wall time every 16
    /// ticks (MCP-36). A call that stops first leaves the reconnect pending, and the next call
    /// for the same client resumes it where it stopped; nothing else resumes or abandons it.
    fn reconnect(
        &mut self,
        client: usize,
        max_ticks: u64,
        budget_s: f64,
    ) -> Result<ReconnectRun, ToolError> {
        let mut pending = match self.pending {
            Some(p) if p.client == client => p,
            Some(p) => {
                return Err(ToolError::failed(format!(
                    "client {}'s reconnect is pending: call netsim_reconnect for client {} to \
                     finish it first",
                    p.client, p.client
                )))
            }
            None => {
                if self.connected[client] {
                    return Err(ToolError::failed(format!("client {client} is connected")));
                }
                let now = harness::now(&self.scene);
                self.reconnects += 1;
                poisoned(self.scene.clients[client]._endpoint.lock())
                    .connect(
                        now,
                        harness::token_at(client as u64 + 1, now, self.reconnects),
                    )
                    .map_err(|err| {
                        ToolError::failed(format!("client {client} did not connect: {err}"))
                    })?;
                PendingReconnect {
                    client,
                    owned: false,
                    phase_ticks: 0,
                }
            }
        };
        // Wall time only bounds the call; the ticks it ran are logged, so a replay stops at the
        // same tick without reading the clock.
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        let mut ran = 0u64;
        let stop = |ran: u64| {
            ran >= max_ticks
                || (ran > 0
                    && ran.is_multiple_of(16)
                    && started.elapsed().as_secs_f64() >= budget_s)
        };
        if !pending.owned {
            let mut conn = self.scene.conn(client);
            while conn.is_none() && pending.phase_ticks < RECONNECT_PHASE_TICKS {
                if stop(ran) {
                    self.pending = Some(pending);
                    return Ok(ReconnectRun {
                        ticks: ran,
                        done: false,
                    });
                }
                self.frame();
                ran += 1;
                pending.phase_ticks += 1;
                conn = self.scene.conn(client);
            }
            let Some(conn) = conn else {
                self.pending = None;
                return Err(ToolError::failed(format!(
                    "client {client} did not reach the server in {RECONNECT_PHASE_TICKS} ticks"
                )));
            };
            poisoned(self.scene.server_world.lock())
                .insert(self.scene.pawns[client], euc_replication::Owner(conn))
                .map_err(|err| {
                    self.pending = None;
                    ToolError::failed(err.to_string())
                })?;
            pending.owned = true;
            pending.phase_ticks = 0;
        }
        while self.scene.own_pawn(client).is_none() && pending.phase_ticks < RECONNECT_PHASE_TICKS {
            if stop(ran) {
                self.pending = Some(pending);
                return Ok(ReconnectRun {
                    ticks: ran,
                    done: false,
                });
            }
            self.frame();
            ran += 1;
            pending.phase_ticks += 1;
        }
        self.pending = None;
        if self.scene.own_pawn(client).is_none() {
            return Err(ToolError::failed(format!(
                "client {client} connected but does not predict its pawn"
            )));
        }
        self.connected[client] = true;
        Ok(ReconnectRun {
            ticks: ran,
            done: true,
        })
    }
}

pub(crate) fn scene_setup(name: &str) -> Result<(&'static str, Setup), ToolError> {
    match name {
        "course" => Ok(("harness:course", Setup::pawn())),
        "hitreg" => Ok(("harness:hitreg", euc_gameplay_net::hitreg::setup())),
        "soak" => Ok((
            euc_verify_scenes::soak::SCENE,
            euc_verify_scenes::soak::setup(),
        )),
        _ => Err(ToolError::invalid(
            "/scene",
            "must be `course`, `hitreg` or `soak`",
        )),
    }
}

/// One client's row of `netsim_stats`: its connection, sync, pawn, link, transport numbers,
/// prediction and interpolation.
pub(crate) fn client_row(client: &Client, i: usize, link: &LinkArgs) -> Value {
    let transport = poisoned(client._endpoint.lock())
        .connections()
        .find(|c| c.is_connected())
        .map(|c| c.stats().clone());
    let prediction = client.netcode.inspect(|p, _, _| p.stats().clone());
    let (delay_ms, interp, owns_pawn) = {
        let mut world = poisoned(client.world.lock());
        let owns = predicted_pawn(&mut world).is_some();
        world
            .resource::<InterpolationClock>()
            .map_or((None, None, owns), |clock| {
                (Some(clock.delay_ms()), Some(clock.stats()), owns)
            })
    };
    let synced = client.netcode.clock_sync().is_some_and(|s| s.is_synced());
    json!({
        "client": i,
        "connected": transport.is_some(),
        "synced": synced,
        "owns_pawn": owns_pawn,
        "link": link.json(),
        "rtt_ms": transport.as_ref().map(|t| t.srtt_ms),
        "jitter_ms": transport.as_ref().map(|t| t.jitter_ms),
        "loss_pct": transport.as_ref().map(|t| t.loss_ratio * 100.0),
        "up_bytes_per_s": transport.as_ref().map(|t| t.send_bytes_per_sec),
        "down_bytes_per_s": transport.as_ref().map(|t| t.recv_bytes_per_sec),
        "up_bytes": transport.as_ref().map(|t| t.bytes_sent),
        "down_bytes": transport.as_ref().map(|t| t.bytes_received),
        "rollbacks": prediction.as_ref().map(|p| p.rollbacks),
        "resimulated_ticks": prediction.as_ref().map(|p| p.ticks_resimulated),
        "resyncs": prediction.as_ref().map(|p| p.resyncs),
        "interp_delay_ms": delay_ms,
        "interp_frames": interp.map(|s| s.frames),
        "interp_starved_frames": interp.map(|s| s.starved_frames),
    })
}

/// The pawn this world's client predicts: its own.
pub(crate) fn predicted_pawn(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()
}

/// Every pawn in `world`, in entity order: its id, position and whether this side predicts it.
pub(crate) fn pawn_rows(world: &mut World) -> Vec<Value> {
    let mut rows: Vec<(u64, Value)> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect::<Vec<_>>()
        .into_iter()
        .filter_map(|e| {
            let t = world.get::<euc_physics::WorldTransform>(e)?;
            let p = t.position.0;
            Some((
                e.to_bits(),
                json!({
                    "entity": e.agent_id(),
                    "pos": [p.x, p.y, p.z],
                    "predicted": world.get::<Predicted>(e).is_some(),
                }),
            ))
        })
        .collect();
    rows.sort_by_key(|row| row.0);
    rows.into_iter().map(|row| row.1).collect()
}

/// A pawn's position on `axis` (0 x, 1 y, 2 z).
pub(crate) fn axis_of(world: &World, pawn: Entity, axis: usize) -> Option<f64> {
    let t = world.get::<euc_physics::WorldTransform>(pawn)?;
    Some([t.position.0.x, t.position.0.y, t.position.0.z][axis])
}

fn not_networked(id: &str) -> ToolError {
    ToolError::not_found(
        format!("networked session `{id}`"),
        "Open one with netsim_open.",
    )
}

fn client_arg(args: &Args<'_>, session: &NetSession) -> Result<usize, ToolError> {
    let bad = || {
        ToolError::invalid(
            "/client",
            format!("must be a client from 0 to {}", session.clients() - 1),
        )
    };
    let i = args.u64("client").ok_or_else(bad)? as usize;
    if i >= session.clients() {
        return Err(bad());
    }
    Ok(i)
}

/// `netsim_open`'s scene arguments, checked: both forms take the same ones.
pub(crate) struct OpenArgs {
    pub clients: usize,
    pub seed: u64,
    pub link: LinkArgs,
    pub scene: &'static str,
    pub setup: Setup,
}

impl OpenArgs {
    /// Checks every scene argument before anything is built.
    pub(crate) fn parse(net: &Value) -> Result<Self, ToolError> {
        let clients = match net.get("clients").map(Value::as_u64) {
            Some(Some(n)) if (1..=MAX_NET_CLIENTS).contains(&n) => n as usize,
            _ => {
                return Err(ToolError::invalid(
                    "/clients",
                    format!("must be an integer from 1 to {MAX_NET_CLIENTS}"),
                ));
            }
        };
        match net.get("tick_hz").map(Value::as_u64) {
            None | Some(Some(60)) => {}
            _ => {
                return Err(ToolError::invalid(
                    "/tick_hz",
                    "a networked session ticks at 60 Hz",
                ));
            }
        }
        let seed = match net.get("seed") {
            None => 1,
            Some(v) => v
                .as_u64()
                .ok_or_else(|| ToolError::invalid("/seed", "must be a non-negative integer"))?,
        };
        let link = LinkArgs::parse(net.get("link"), "/link")?;
        let (scene, setup) = scene_setup(net["scene"].as_str().unwrap_or("course"))?;
        Ok(Self {
            clients,
            seed,
            link,
            scene,
            setup,
        })
    }
}

/// `netsim_open`: checks every argument, then builds the scene and connects every client.
pub(crate) fn open(sessions: &mut Sessions, args: &Args<'_>) -> Result<Value, ToolError> {
    if args.str("mode") == Some("process") {
        return Err(ToolError::failed(
            "this server runs no process sessions; eucalyptus-mcp serve does",
        ));
    }
    if args.str("transport") == Some("udp") {
        return Err(ToolError::failed(
            "a networked session over UDP runs its server and clients in child processes, \
             which only eucalyptus-mcp serve starts; this server runs the loopback form only",
        ));
    }
    let net = args.0;
    let OpenArgs {
        clients,
        seed,
        link,
        scene: scene_name,
        setup,
    } = OpenArgs::parse(net)?;
    if sessions.net.len() >= MAX_NET_SESSIONS {
        return Err(ToolError::failed(format!(
            "{MAX_NET_SESSIONS} networked sessions are open; close one with netsim_close"
        )));
    }
    let id = match args.str("id") {
        Some(id) if sessions.is_open(id) => {
            return Err(ToolError::invalid("/id", format!("session `{id}` is open")));
        }
        Some(id) => id.to_string(),
        None => loop {
            let id = format!("n{}", sessions.next_net_id);
            sessions.next_net_id += 1;
            if !sessions.is_open(&id) {
                break id;
            }
        },
    };
    let mut scene = Scene::with_conditioners(
        clients,
        |i| link.conditioner(link_seed(seed, i)),
        false,
        setup,
    );
    scene
        .try_connect_and_own()
        .map_err(|why| ToolError::failed(format!("the networked session did not start: {why}")))?;
    // What a replay opens with: the same scene, in whichever process replays it.
    let mut open = net.clone();
    for key in HOST_OPEN_ARGS {
        open.as_object_mut().map(|o| o.remove(key));
    }
    let session = NetSession {
        t0: harness::server_tick(&scene),
        scene,
        scene_name,
        open,
        seed,
        links: vec![link; clients],
        connected: vec![true; clients],
        tick: 0,
        reconnects: 0,
        pending: None,
        log: Vec::new(),
        tick_times: TickTimes::default(),
    };
    let out = json!({
        "session": id,
        "tick": 0,
        "tick_hz": 60,
        "scene": scene_name,
        "clients": clients,
        "seed": seed,
        "link": link.json(),
        "server_tick": session.t0,
        "sides": std::iter::once("server".to_string())
            .chain((0..clients).map(|i| format!("client:{i}")))
            .collect::<Vec<_>>(),
        "hashes": session.hashes()?,
    });
    sessions.net.insert(id, session);
    Ok(out)
}

/// The wall budget of a stepping call made in `ctx`. A replayed call has none (MCP-37): its
/// logged `ticks` and `max_ticks` already bound it, and a slow host must not cut it short where
/// the original ran on, or the replay would end at another tick. Only `replay_calls` makes a
/// replay context; a client's name never does.
fn call_budget_s(sessions: &Sessions, ctx: &CallContext) -> f64 {
    if ctx.is_replay() {
        f64::INFINITY
    } else {
        sessions.net_call_budget_s
    }
}

/// Handles a `session_*` tool on a networked session. `None` when `tool` is not about one.
pub(crate) fn session_tool(
    sessions: &mut Sessions,
    tool: &str,
    args: &Args<'_>,
    ctx: &CallContext,
) -> Option<Result<Value, ToolError>> {
    let id = args.str("session")?;
    if !sessions.net.contains_key(id) {
        return None;
    }
    let budget_s = call_budget_s(sessions, ctx);
    Some(match tool {
        "session_step" => step_within(
            sessions,
            id,
            args.u64("ticks").unwrap_or(1),
            "session_step",
            budget_s,
        ),
        "session_call_log" => {
            let session = &sessions.net[id];
            session.status(id).map(|mut out| {
                out["open_tool"] = "netsim_open".into();
                out["open"] = session.open.clone();
                out["hash"] = out["hashes"]["server"].clone();
                out["calls"] = json!(session.log);
                out
            })
        }
        "session_close" => {
            sessions.net.remove(id);
            Ok(json!({ "closed": id, "open": sessions.open_ids() }))
        }
        "session_snapshot" | "session_restore" => Err(ToolError::failed(format!(
            "a networked session has no snapshot: transport and reliability state and the \
             conditioners' queues have no snapshot form yet ({SNAPSHOT_WP}). Replay the call \
             log instead: session_call_log gives the open arguments and every call, and \
             replaying them reaches the same state hash on every side."
        ))),
        _ => Err(ToolError::failed(format!(
            "`{tool}` does not work on a networked session; see the netsim_* tools"
        ))),
    })
}

/// The most ticks one reconnect steps: both of its phases.
const MAX_RECONNECT_TICKS: u64 = 2 * RECONNECT_PHASE_TICKS;

/// `netsim_reconnect` on `session`: at most `max_ticks` this call and `budget_s` of wall time.
/// The log holds the ticks the call ran as its `max_ticks` when the budget cut it short, so a
/// replay stops at the same tick and the next logged call resumes it (MCP-36).
fn reconnect_call(
    session: &mut NetSession,
    id: &str,
    client: usize,
    max_ticks: u64,
    budget_s: f64,
) -> Result<Value, ToolError> {
    let at = session.tick;
    let run = session.reconnect(client, max_ticks, budget_s)?;
    let mut args = json!({ "session": id, "client": client });
    if !run.done {
        args["max_ticks"] = run.ticks.into();
    }
    session.log.push(RecordedCall {
        tick: at,
        tool: "netsim_reconnect".into(),
        args,
    });
    let mut out = session.status(id)?;
    out["client"] = client.into();
    out["ticks_run"] = run.ticks.into();
    out["connected"] = run.done.into();
    out["truncated"] = (!run.done).into();
    Ok(out)
}

fn step_within(
    sessions: &mut Sessions,
    id: &str,
    ticks: u64,
    tool: &str,
    budget_s: f64,
) -> Result<Value, ToolError> {
    if ticks == 0 || ticks > MAX_NET_STEP {
        return Err(ToolError::invalid(
            "/ticks",
            format!("a networked session steps 1 to {MAX_NET_STEP} ticks a call"),
        ));
    }
    let session = sessions.net.get_mut(id).ok_or_else(|| not_networked(id))?;
    let at = session.tick;
    let ran = session.step(ticks, budget_s);
    // The log holds what ran, so a call cut short replays to the same place.
    session.log.push(RecordedCall {
        tick: at,
        tool: tool.to_string(),
        args: json!({ "session": id, "ticks": ran }),
    });
    let mut out = session.status(id)?;
    out["ticks_run"] = ran.into();
    out["truncated"] = (ran < ticks).into();
    Ok(out)
}

/// The `netsim_*` tools: open a networked session, read both ends, change its links.
pub struct NetSimSurface(pub SharedSessions);

impl AgentSurface for NetSimSurface {
    fn namespace(&self) -> &'static str {
        "netsim"
    }

    fn summary(&self) -> &'static str {
        "Networked sessions: a server and its clients on a simulated network. Read each side's pawns and net stats, change a link, drop and reconnect a client. No tool takes an address or a port."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let link = link_schema();
        let client = json!({ "type": "integer", "minimum": 0, "maximum": MAX_NET_CLIENTS - 1, "description": "A client's index, from 0." });
        let side = json!({ "type": "string", "pattern": "^(server|client:[0-9]{1,2})$", "default": "server", "description": "Whose world: `server`, or `client:<i>`." });
        vec![
            ToolDesc::new(
                "netsim_open",
                "Open a networked session",
                "Opens a server and `clients` clients on a simulated network, every client connected, synced and predicting its pawn, paused at tick 0. The scene is the engine's network test scene with its production transport, replication and netcode; the result names it. Each client has its own seeded link. Returns the session id and every side's state hash. session_step, session_call_log and session_close work on it; session_snapshot and session_restore do not (replay the call log instead). Up to 2 are open at once. On `eucalyptus-mcp serve` it runs in its own child process unless mode is `in_process`. With transport `udp` the server and every client run as separate child processes over real UDP on 127.0.0.1 and free-run on the wall clock: the open returns once every client is connected, synced and predicting (or fails and stops every child after mcp.netsim_udp_open_budget_s); session_step(n) waits for n server ticks and returns the ticks run; every result says clock `wall`, and its hashes are marked deterministic false with the tick each was taken at; replay_calls and snapshots are refused.",
                Permission::NetSimulate,
            )
            .output(serde_json::json!({"type": "object", "properties": {"clients": {"type": "integer"}, "hashes": {"type": "object", "properties": {"client:0": {"type": "string"}, "client:1": {"type": "string"}, "client:2": {"type": "string"}, "client:3": {"type": "string"}, "server": {"type": "string"}}}, "link": {"type": "object", "properties": {"jitter_ms": {"type": "number"}, "latency_ms": {"type": "number"}, "loss_pct": {"type": "number"}, "reorder_pct": {"type": "number"}}}, "scene": {"type": "string"}, "seed": {"type": "integer"}, "server_tick": {"type": "integer"}, "session": {"type": "string"}, "sides": {"type": "array", "items": {"type": "string"}}, "tick": {"type": "integer"}, "tick_hz": {"type": "integer"}}, "required": ["clients", "hashes", "link", "scene", "seed", "server_tick", "session", "sides", "tick", "tick_hz"]}))
            .example("Four clients on a 100 ms round trip with 1% loss", json!({"clients": 4, "link": {"latency_ms": 50, "loss_pct": 1}, "seed": 7}))
            .input(open_schema()),
            ToolDesc::new(
                "netsim_stats",
                "Read a networked session's net stats",
                "For each client: whether it is connected, synced and predicting its pawn, its link, round-trip time, jitter, loss, bytes up and down (a second's rate and the total), rollbacks, re-simulated ticks, resyncs, and its interpolation delay and starved frames. For the server: connections, bytes a second, and its own tick time (p50, p95, p99 in µs: wall time on this host, reported and never judged).",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"clients": {"type": "array", "items": {"type": "object", "properties": {"client": {"type": "integer"}, "connected": {"type": "boolean"}, "down_bytes": {"type": "integer"}, "down_bytes_per_s": {"type": "integer"}, "interp_delay_ms": {"type": "number"}, "interp_frames": {"type": "integer"}, "interp_starved_frames": {"type": "integer"}, "jitter_ms": {"type": "number"}, "link": {"type": "object", "properties": {"jitter_ms": {"type": "number"}, "latency_ms": {"type": "number"}, "loss_pct": {"type": "number"}, "reorder_pct": {"type": "number"}}}, "loss_pct": {"type": "number"}, "owns_pawn": {"type": "boolean"}, "resimulated_ticks": {"type": "integer"}, "resyncs": {"type": "integer"}, "rollbacks": {"type": "integer"}, "rtt_ms": {"type": "number"}, "synced": {"type": "boolean"}, "up_bytes": {"type": "integer"}, "up_bytes_per_s": {"type": "integer"}}}}, "scene": {"type": "string"}, "server": {"type": "object", "properties": {"connections": {"type": "integer"}, "down_bytes_per_s": {"type": "integer"}, "tick_time": {}, "up_bytes_per_s": {"type": "integer"}}}, "server_tick": {"type": "integer"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["clients", "scene", "server", "server_tick", "session", "tick"]}))
            .example("A session's stats", json!({"session": "n1"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg() },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "netsim_observe",
                "Read one side's pawns",
                "The pawns in the server's world or one client's, with each one's position and whether that side predicts it, and that side's state hash. A client draws other players behind the server, so the sides differ while pawns move and agree at rest.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"hash": {"type": "string"}, "pawns": {"type": "array", "items": {"type": "object", "properties": {"entity": {"type": "string"}, "pos": {"type": "array", "items": {"type": "number"}}, "predicted": {"type": "boolean"}}}}, "session": {"type": "string"}, "side": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["hash", "pawns", "session", "side", "tick"]}))
            .example("What client 0 sees", json!({"session": "n1", "side": "client:0"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "side": side.clone() },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "netsim_link_set",
                "Change a client's link",
                "Sets the simulated link of one client, or of every client when `client` is left out: latency each way, jitter, loss and reorder. Datagrams already in flight keep their schedule. The change is in the call log.",
                Permission::NetSimulate,
            )
            .output(serde_json::json!({"type": "object", "properties": {"clients": {"type": "array", "items": {"type": "integer"}}, "link": {"type": "object", "properties": {"jitter_ms": {"type": "number"}, "latency_ms": {"type": "number"}, "loss_pct": {"type": "number"}, "reorder_pct": {"type": "number"}}}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["clients", "link", "session", "tick"]}))
            .example("A bad link for client 2", json!({"session": "n1", "client": 2, "link": {"latency_ms": 150, "loss_pct": 5}}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "client": client.clone(), "link": link },
                "required": ["session", "link"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "netsim_disconnect",
                "Disconnect a client",
                "Closes one client's connection, as a player leaving does. Its pawn stays in the server's world without an owner.",
                Permission::NetSimulate,
            )
            .output(serde_json::json!({"type": "object", "properties": {"client": {"type": "integer"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["client", "session", "tick"]}))
            .example("Drop client 1", json!({"session": "n1", "client": 1}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "client": client.clone() },
                "required": ["session", "client"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "netsim_reconnect",
                "Reconnect a client",
                "Connects a disconnected client again, steps the session until the server has it and it predicts its pawn again (at most 1,200 ticks), and returns the ticks that took. A call stops at 30 s of wall time, or at `max_ticks`, with `truncated` true, `connected` false and the ticks it ran in the call log; the reconnect is then pending, and the next netsim_reconnect for that client resumes it (no other client can start one until it finishes).",
                Permission::NetSimulate,
            )
            .version(2)
            .example("Bring client 1 back", json!({"session": "n1", "client": 1}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "client": client,
                    "max_ticks": { "type": "integer", "minimum": 1, "maximum": MAX_RECONNECT_TICKS, "description": "Ticks this call steps at most; a pending reconnect resumes on the next call. The call log records a call cut short with the ticks it ran here." }
                },
                "required": ["session", "client"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "netsim_close",
                "Close a networked session",
                "Closes a networked session and frees its place in the server's count. It closes only networked sessions, so whoever may open one may close it; `session_close` works too, for a caller with `session.manage`.",
                Permission::NetSimulate,
            )
            .output(serde_json::json!({"type": "object", "properties": {"closed": {"type": "string"}, "open": {"type": "array"}}, "required": ["closed", "open"]}))
            .example("Close a session", json!({"session": "n1"}))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg() },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "netsim_run_until",
                "Step until a pawn passes a line",
                "Steps a networked session tick by tick until a player's pawn, as the server or as that player's own client has it, is above or below a value on one axis, or `max_ticks` pass. Returns whether it was met, the last value, the ticks run and every side's state hash. Over UDP the session free-runs: the condition is checked on every tick in the child that owns the view, and the result gives the tick it was met at.",
                Permission::NetSimulate,
            )
            .output(serde_json::json!({"type": "object", "properties": {"hashes": {"type": "object", "properties": {"client:0": {"type": "string"}, "client:1": {"type": "string"}, "client:2": {"type": "string"}, "client:3": {"type": "string"}, "server": {"type": "string"}}}, "met": {"type": "boolean"}, "server_tick": {"type": "integer"}, "session": {"type": "string"}, "tick": {"type": "integer"}, "ticks_run": {"type": "integer"}, "truncated": {"type": "boolean"}, "value": {"type": "number"}}, "required": ["hashes", "met", "server_tick", "session", "tick", "ticks_run", "truncated", "value"]}))
            .example("Until the server has player 0 past x = 5", json!({"session": "n1", "player": 0, "axis": "x", "above": 5.0, "max_ticks": 600}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "side": { "enum": ["server", "client"], "default": "server", "description": "The server's pawn for the player, or the one the player's own client predicts." },
                    "player": { "type": "integer", "minimum": 0, "maximum": MAX_NET_CLIENTS - 1, "description": "The player, by client index." },
                    "axis": { "enum": ["x", "y", "z"] },
                    "above": { "type": "number" },
                    "below": { "type": "number" },
                    "max_ticks": { "type": "integer", "minimum": 1, "maximum": MAX_NET_STEP }
                },
                "required": ["session", "player", "axis", "max_ticks"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut sessions = lock(&self.0);
        let budget_s = call_budget_s(&sessions, ctx);
        if tool == "netsim_open" {
            return open(&mut sessions, &args).map(Into::into);
        }
        let id = args.required_str("session")?;
        if tool == "netsim_close" {
            // Only a networked session: `net.simulate` closes nothing else.
            if sessions.net.remove(id).is_none() {
                return Err(not_networked(id));
            }
            return Ok(json!({ "closed": id, "open": sessions.open_ids() }).into());
        }
        let session = sessions.net.get_mut(id).ok_or_else(|| not_networked(id))?;
        let value = match tool {
            "netsim_stats" => session.stats(id),
            "netsim_observe" => {
                let side = Side::parse(args.str("side"), session.clients())?;
                session.observe(id, side)?
            }
            "netsim_link_set" => {
                let link = LinkArgs::parse(args.0.get("link"), "/link")?;
                let clients: Vec<usize> = match args.0.get("client") {
                    None => (0..session.clients()).collect(),
                    Some(_) => vec![client_arg(&args, session)?],
                };
                for &client in &clients {
                    session.set_link(client, link)?;
                }
                session.record(tool, args.0.clone());
                json!({ "session": id, "clients": clients, "link": link.json(), "tick": session.tick })
            }
            "netsim_disconnect" => {
                let client = client_arg(&args, session)?;
                session.disconnect(client)?;
                session.record(tool, args.0.clone());
                json!({ "session": id, "client": client, "tick": session.tick })
            }
            "netsim_reconnect" => {
                let client = client_arg(&args, session)?;
                let max = args.u64("max_ticks").unwrap_or(MAX_RECONNECT_TICKS);
                reconnect_call(session, id, client, max, budget_s)?
            }
            "netsim_run_until" => {
                let player = args.u64("player").unwrap_or(0) as usize;
                if player >= session.clients() {
                    return Err(ToolError::invalid(
                        "/player",
                        format!("must be a player from 0 to {}", session.clients() - 1),
                    ));
                }
                let side = match args.str("side") {
                    Some("client") => Side::Client(player),
                    _ => Side::Server,
                };
                let axis = match args.str("axis") {
                    Some("x") => 0,
                    Some("y") => 1,
                    _ => 2,
                };
                let (above, below) = (args.f64("above"), args.f64("below"));
                if above.is_some() == below.is_some() {
                    return Err(ToolError::invalid(
                        "/above",
                        "give exactly one of `above` and `below`",
                    ));
                }
                let max = args.u64("max_ticks").unwrap_or(1).min(MAX_NET_STEP);
                let met = |v: Option<f64>| {
                    v.is_some_and(|v| above.is_some_and(|a| v > a) || below.is_some_and(|b| v < b))
                };
                #[allow(clippy::disallowed_methods)]
                let started = Instant::now();
                let at = session.tick;
                let mut value = session.pawn_axis(side, player, axis);
                let mut ran = 0;
                let mut truncated = false;
                while !met(value) && ran < max {
                    session.frame();
                    ran += 1;
                    value = session.pawn_axis(side, player, axis);
                    if ran % 16 == 0 && started.elapsed().as_secs_f64() >= budget_s {
                        truncated = !met(value) && ran < max;
                        break;
                    }
                }
                // Logged as the plain step it was, so a replay does not depend on the budget.
                if ran > 0 {
                    session.log.push(RecordedCall {
                        tick: at,
                        tool: "session_step".into(),
                        args: json!({ "session": id, "ticks": ran }),
                    });
                }
                let mut out = session.status(id)?;
                out["met"] = met(value).into();
                out["value"] = json!(value);
                out["ticks_run"] = ran.into();
                out["truncated"] = truncated.into();
                out
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

/// A link, for `netsim_open` and `netsim_link_set`.
fn link_schema() -> Value {
    json!({
        "type": "object",
        "description": "A simulated link, in numbers only: no address, port or host.",
        "properties": {
            "latency_ms": { "type": "number", "minimum": 0, "maximum": 1000, "description": "Latency each way; the round trip is about twice this. Default 30." },
            "jitter_ms": { "type": "number", "minimum": 0, "maximum": 1000, "description": "Jitter (sigma), at most latency_ms. Default 2." },
            "loss_pct": { "type": "number", "minimum": 0, "maximum": 50, "description": "Datagrams lost, per cent. Default 0." },
            "reorder_pct": { "type": "number", "minimum": 0, "maximum": 50, "description": "Datagrams held back past later ones, per cent. Default 0." }
        },
        "additionalProperties": false
    })
}

/// `netsim_open`'s arguments.
fn open_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "clients": { "type": "integer", "minimum": 1, "maximum": MAX_NET_CLIENTS },
            "link": link_schema(),
            "seed": { "type": "integer", "minimum": 0, "description": "Seeds every link's loss and jitter. Default 1." },
            "tick_hz": { "enum": [60], "default": 60 },
            "scene": { "enum": ["course", "hitreg", "soak"], "default": "course", "description": "The test scene: pawns walking a course, shooter and target pairs, or the net soak's armed pairs in a walled yard with anti-cheat on both ends (harness:soak)." },
            "transport": { "enum": ["loopback", "udp"], "default": "loopback", "description": "`loopback`: every side in one process on a simulated network and clock, deterministic and replayable. `udp`: the server and each client in a child process of their own over real UDP sockets on 127.0.0.1 (ports chosen by the OS, never named), free-running on the wall clock. Only `eucalyptus-mcp serve` runs `udp`; not with mode `in_process`." },
            "mode": { "enum": ["in_process", "process"], "description": "Where the session runs. Default: a child process where the server runs them, else this server." },
            "memory_mb": { "type": "integer", "minimum": 256, "maximum": 131072, "description": "Process mode: memory past which the child is stopped." },
            "wall_s": { "type": "integer", "minimum": 10, "maximum": 86400, "description": "Process mode: wall time after which the session is closed." },
            "id": { "type": "string", "pattern": "^[a-z][a-z0-9]{0,15}$", "description": "Open under this id instead of the next `n<k>`." }
        },
        "required": ["clients"],
        "additionalProperties": false
    })
}

pub(crate) type NetSessions = BTreeMap<String, NetSession>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_is_send() {
        fn send<T: Send>() {}
        // A networked session lives in the shared session store.
        send::<NetSession>();
    }

    #[test]
    fn a_step_past_its_wall_budget_stops_and_says_so() {
        let shared = Sessions::sandbox();
        let mut sessions = lock(&shared);
        let args = json!({ "clients": 1 });
        let opened = open(&mut sessions, &Args(&args)).unwrap();
        let id = opened["session"].as_str().unwrap().to_string();
        // No budget at all: the first check, after 16 ticks, ends the call.
        let ran = sessions.net.get_mut(&id).unwrap().step(1000, 0.0);
        assert_eq!(ran, 16);
        let session = sessions.net.get_mut(&id).unwrap();
        assert_eq!(session.tick, 16);
        assert_eq!(session.step(40, f64::INFINITY), 40);
        // Through the tool, the log holds what ran and the result says it was cut.
        let cut = step_within(&mut sessions, &id, 100, "session_step", 0.0).unwrap();
        assert_eq!(
            (cut["ticks_run"].as_u64(), cut["truncated"].as_bool()),
            (Some(16), Some(true))
        );
        let logged = sessions.net[&id].log.last().unwrap();
        assert_eq!(logged.args["ticks"], 16);
        assert_eq!(logged.tick, 56);
    }

    /// MCP-36: a reconnect past the wall budget stops at the first check, logs the ticks it
    /// ran, and a second call resumes it to connected.
    #[test]
    fn a_reconnect_past_its_wall_budget_stops_logs_and_resumes() {
        let shared = Sessions::sandbox();
        let mut sessions = lock(&shared);
        let opened = open(&mut sessions, &Args(&json!({ "clients": 1 }))).unwrap();
        let id = opened["session"].as_str().unwrap().to_string();
        let session = sessions.net.get_mut(&id).unwrap();
        // A slow link, so the reconnect takes longer than the first check's 16 ticks.
        session
            .set_link(
                0,
                LinkArgs {
                    latency_ms: 200.0,
                    ..LinkArgs::default()
                },
            )
            .unwrap();
        session.disconnect(0).unwrap();
        session.step(2400, f64::INFINITY);
        let cut = reconnect_call(session, &id, 0, MAX_RECONNECT_TICKS, 0.0).unwrap();
        assert_eq!(
            (cut["ticks_run"].as_u64(), cut["truncated"].as_bool()),
            (Some(16), Some(true)),
            "{cut}"
        );
        assert!(session.pending.is_some());
        assert!(!session.connected[0]);
        let logged = session.log.last().unwrap();
        assert_eq!(logged.tool, "netsim_reconnect");
        assert_eq!(logged.args["max_ticks"], 16);
        let rest = reconnect_call(session, &id, 0, MAX_RECONNECT_TICKS, f64::INFINITY).unwrap();
        assert_eq!(rest["connected"].as_bool(), Some(true), "{rest}");
        assert!(session.pending.is_none());
        assert!(session.connected[0]);
        assert!(session.log.last().unwrap().args.get("max_ticks").is_none());
    }

    /// MCP-37: a replayed call runs without the wall budget. Under a budget of 0 a live step and
    /// a live reconnect stop at the first check, but a replay of a log made under the normal
    /// budget runs every logged tick and reaches the same hash.
    #[test]
    fn a_replayed_call_runs_without_the_wall_budget() {
        use euc_agent_surface::{Grants, Registry};
        let registry = |budget_s: f64| {
            let shared = Sessions::sandbox();
            lock(&shared).net_call_budget_s = budget_s;
            let mut registry = Registry::new(Grants::all());
            registry
                .register(crate::SessionSurface(shared.clone()))
                .unwrap();
            registry.register(NetSimSurface(shared)).unwrap();
            registry
        };
        let call = |registry: &mut Registry, tool: &str, args: Value| {
            registry
                .call(tool, &args, &CallContext::new("test"))
                .map(|out| out.value)
                .unwrap()
        };

        // The original, under the normal budget: steps past the first check and a reconnect.
        let mut original = registry(NET_CALL_BUDGET_S);
        let opened = call(
            &mut original,
            "netsim_open",
            json!({ "clients": 2, "seed": 3 }),
        );
        let id = opened["session"].clone();
        call(
            &mut original,
            "session_step",
            json!({ "session": id, "ticks": 120 }),
        );
        // A slow link, so the reconnect runs past the first check's 16 ticks.
        call(
            &mut original,
            "netsim_link_set",
            json!({ "session": id, "client": 1, "link": { "latency_ms": 200 } }),
        );
        call(
            &mut original,
            "netsim_disconnect",
            json!({ "session": id, "client": 1 }),
        );
        call(
            &mut original,
            "session_step",
            json!({ "session": id, "ticks": 2400 }),
        );
        let back = call(
            &mut original,
            "netsim_reconnect",
            json!({ "session": id, "client": 1 }),
        );
        assert_eq!(back["connected"], true, "{back}");
        assert!(back["ticks_run"].as_u64().unwrap() > 16, "{back}");
        let log = call(&mut original, "session_call_log", json!({ "session": id }));

        // A host where every call would cross the budget: a live call keeps it...
        let mut slow = registry(0.0);
        let live = call(&mut slow, "netsim_open", json!({ "clients": 2, "seed": 3 }));
        let cut = call(
            &mut slow,
            "session_step",
            json!({ "session": live["session"], "ticks": 120 }),
        );
        assert_eq!(
            (cut["ticks_run"].as_u64(), cut["truncated"].as_bool()),
            (Some(16), Some(true)),
            "{cut}"
        );
        call(
            &mut slow,
            "netsim_close",
            json!({ "session": live["session"] }),
        );

        // ...and the replay runs every logged tick to the same hash.
        let report = crate::replay_calls(&mut slow, &log, &log["open"]).unwrap();
        assert_eq!(report["same_ticks"], true, "{report} {log}");
        assert_eq!(report["same_hash"], true, "{report} {log}");
        assert_eq!(report["tick"], log["tick"]);
    }

    /// MCP-37 review (C2): a name a client chooses grants nothing. A client that initializes as
    /// `replay` keeps the wall budget, so under a budget of 0 its step stops at the first check.
    #[test]
    fn a_client_named_replay_keeps_the_wall_budget() {
        use euc_agent_surface::{Grants, Registry};
        let shared = Sessions::sandbox();
        lock(&shared).net_call_budget_s = 0.0;
        let mut registry = Registry::new(Grants::all());
        registry
            .register(crate::SessionSurface(shared.clone()))
            .unwrap();
        registry.register(NetSimSurface(shared)).unwrap();
        let mut server = crate::McpServer::new(registry);
        server.handle(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": REPLAY_CLIENT }
            }}),
        );
        assert_ne!(server.client(), REPLAY_CLIENT);
        let mut call = |id: u64, tool: &str, args: Value| {
            let reply = server
                .handle(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": { "name": tool, "arguments": args } }))
                .unwrap();
            assert_ne!(reply["result"]["isError"], true, "{reply}");
            reply["result"]["structuredContent"].clone()
        };
        let opened = call(2, "netsim_open", json!({ "clients": 2, "seed": 3 }));
        let cut = call(
            3,
            "session_step",
            json!({ "session": opened["session"], "ticks": 120 }),
        );
        assert_eq!(
            (cut["ticks_run"].as_u64(), cut["truncated"].as_bool()),
            (Some(16), Some(true)),
            "{cut}"
        );
    }

    #[test]
    fn link_seeds_differ_by_client_and_seed() {
        let seeds: std::collections::BTreeSet<u64> = (0..32)
            .flat_map(|client| (0..8).map(move |seed| link_seed(seed, client)))
            .collect();
        assert_eq!(seeds.len(), 32 * 8);
    }

    #[test]
    fn tick_times_keep_the_newest_and_rank_them() {
        let mut times = TickTimes::default();
        assert!(times.percentiles().is_null());
        for us in 1..=100 {
            times.push(us);
        }
        let p = times.percentiles();
        assert_eq!(
            (
                p["p50_us"].as_u64(),
                p["p95_us"].as_u64(),
                p["p99_us"].as_u64()
            ),
            (Some(50), Some(95), Some(99))
        );
        for _ in 0..TICK_SAMPLES {
            times.push(7);
        }
        let p = times.percentiles();
        assert_eq!(p["samples"], TICK_SAMPLES);
        assert_eq!(p["p99_us"], 7);
    }
}
