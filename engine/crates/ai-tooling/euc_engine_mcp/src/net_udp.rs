//! The UDP form of a networked session (MCP-23), inside its children: one `eucalyptus-session`
//! runs the server part and one runs each client part, over real UDP sockets on 127.0.0.1.
//!
//! - **The mode** is chosen by the child's first stdin line, `{"net_udp": {...}}`, never by an
//!   argument. That line carries the role, the scene, the client count, the session's connect
//!   key (hex) and, for a client, its index, its link, its seed and the server's port: a `u16`,
//!   never an address or a host name. No error about the line echoes it.
//! - **Sockets.** Every part binds 127.0.0.1 port 0 (`harness::Net::Udp`), and the bind is
//!   checked to be IPv4 loopback. The server disconnects any connection whose peer is not
//!   loopback (defence in depth: nothing else can reach a socket bound there). Any local user can
//!   reach the ports; the per-session key gates the handshake, and the transport drops unknown
//!   peers before it.
//! - **Time.** Each child builds its part and steps it on its own thread, paced at 60 Hz on the
//!   wall clock, so the session free-runs: a real socket cannot be paused. A tick that starts
//!   more than one tick late is counted (`late_ticks`); a stall of over a second is skipped, not
//!   caught up, and counted (`skipped_ticks`). Both are reported, never judged here.
//! - **Calls.** After the first line, each line is one call (`{"tool": ..., "args": ...}`), and
//!   each answer one line, as for process sessions. Reads lock the part between ticks; `wait`
//!   and `run_until` wait for the stepping thread, and `run_until`'s condition is checked on
//!   every tick in the child that owns the view, so a crossing is never missed.
//! - **Cleanup.** A thread watches stdin and exits the process as soon as it closes, mid-run or
//!   idle, so no child outlives its host. The stepping thread checks the memory limit every
//!   second and exits with [`EXIT_MEMORY`] past it, and exits with [`EXIT_WALL`] once the
//!   session's wall time is up.
//! - **The soak** (`scene: "soak"`, MCP-23 PR 2b): each child also keeps its side's record of
//!   the net soak ([`euc_verify_scenes::soak::records`]) on its stepping thread, and answers
//!   `soak_begin`, `soak_end`, `soak_idle`, `soak_feet`, `soak_obs` and `soak_records`. The last
//!   two write their records as `{"record": ...}` lines before the answer line, each bounded
//!   (L6); the host reads them with `UdpSession::ask_records`.

use std::io::{BufRead, Write};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use euc_agent_surface::{ToolError, ToolOutput};
use euc_ecs::World;
use euc_gameplay_net::harness::{self, Client, ClientPart, Net, ServerPart, Setup, DT};
use euc_replication::Owner;
use euc_transport::{DisconnectReason, Key, NetInstant};
use serde_json::{json, Value};

use crate::net_session::{
    axis_of, client_row, link_seed, pawn_rows, poisoned, predicted_pawn, scene_setup, LinkArgs,
};
use crate::process::{encode_result, resident_mb, EXIT_MEMORY};
use crate::sessions::state_hash;
use euc_verify_scenes::soak::{self, records};
use euc_verify_scenes::udp;

/// The exit code of a UDP session child whose session's wall time ran out.
pub use euc_verify_scenes::process::EXIT_WALL;
/// One tick at 60 Hz.
const PERIOD: Duration = Duration::from_nanos(16_666_667);
/// Ticks a client stands, connected, synced and predicting, before its script starts: as
/// `Scene::try_connect_and_own` lets clock sync settle.
const SETTLE_TICKS: u64 = 180;
/// Ticks of the harness's per-tick records a UDP child keeps (#440 review, F6): a free-running
/// child would otherwise grow by a row a tick for its whole wall time. One minute at 60 Hz.
pub const KEPT_TICKS: usize = 3600;
/// A stall longer than this is skipped rather than caught up.
const MAX_CATCH_UP: u32 = 60;

/// Whether a child's first line asks for this mode.
pub(crate) fn is_start(value: &Value) -> bool {
    udp::Start::is_start(value)
}

#[derive(Clone, Copy, Debug)]
enum Role {
    Server,
    Client {
        index: usize,
        server_port: u16,
        link: LinkArgs,
        seed: u64,
    },
}

/// What the first line says (the shared protocol's [`udp::Start`]), with the scene and the link
/// read. It has no `Debug`; the key's own is redacted.
struct Start {
    role: Role,
    clients: usize,
    setup: Setup,
    key: Key,
    wall_s: u64,
    /// The soak scene: each side keeps its record (MCP-23 PR 2b).
    soak: bool,
}

impl Start {
    /// Reads the first line's `net_udp` object. The errors name the field, never its value.
    fn parse(value: &Value) -> Result<Self, String> {
        let start = udp::Start::parse(value, crate::MAX_NET_CLIENTS)?;
        let bad = |field: &str| format!("the net_udp line's `{field}` is missing or out of range");
        let (_, setup) = scene_setup(&start.scene).map_err(|_| bad("scene"))?;
        let role = match &start.role {
            udp::Role::Server => Role::Server,
            udp::Role::Client {
                index,
                server_port,
                link,
                seed,
            } => Role::Client {
                index: *index,
                server_port: *server_port,
                link: LinkArgs::parse(Some(link).filter(|l| !l.is_null()), "/link")
                    .map_err(|_| bad("link"))?,
                seed: *seed,
            },
        };
        Ok(Self {
            role,
            clients: start.clients,
            setup,
            key: start.key(),
            wall_s: start.wall_s,
            soak: start.scene == "soak",
        })
    }
}

/// The server's own tick times, as `netsim_stats` reports them: wall time, never judged.
#[derive(Default)]
struct TickTimes(Vec<u32>, usize);

impl TickTimes {
    fn push(&mut self, us: u32) {
        if self.0.len() < 3600 {
            self.0.push(us);
        } else {
            self.0[self.1] = us;
        }
        self.1 = (self.1 + 1) % 3600;
    }

    fn json(&self) -> Value {
        if self.0.is_empty() {
            return Value::Null;
        }
        let mut sorted = self.0.clone();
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

enum Part {
    Server {
        part: Box<ServerPart>,
        clients: usize,
        times: TickTimes,
    },
    Client {
        client: Box<Client>,
        index: usize,
        link: LinkArgs,
        seed: u64,
        server_port: u16,
        key: Key,
        /// Frames the client draws each tick (`Setup::frames_per_tick`).
        frames_per_tick: u32,
        /// Ticks it has stood connected, synced and predicting, until its script starts.
        settled: u64,
        ready: bool,
    },
}

/// A `run_until` in progress: checked after every tick on the stepping thread.
struct Watch {
    /// The pawn's owner, by client index.
    player: usize,
    axis: usize,
    above: Option<f64>,
    below: Option<f64>,
    max_ticks: u64,
    from: u64,
    /// (met, last value, ticks run) once it is over.
    done: Option<(bool, Option<f64>, u64)>,
}

impl Watch {
    fn met(&self, value: Option<f64>) -> bool {
        value
            .is_some_and(|v| self.above.is_some_and(|a| v > a) || self.below.is_some_and(|b| v < b))
    }
}

/// A side's record of the net soak, kept on the stepping thread.
enum SoakTrack {
    Server(Box<records::ServerTrack>),
    Client(Box<records::ClientTrack>),
}

struct Inner {
    part: Part,
    soak: Option<SoakTrack>,
    /// A stand-still for the scripts, applied on the stepping thread at its next tick.
    idle: Option<bool>,
    /// Ticks run since the child started stepping.
    tick: u64,
    late_ticks: u64,
    skipped_ticks: u64,
    watch: Option<Watch>,
}

fn world_of(world: &Mutex<World>) -> MutexGuard<'_, World> {
    poisoned(world.lock())
}

struct Shared {
    inner: Mutex<Inner>,
    ticked: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        poisoned(self.inner.lock())
    }
}

/// What the child's loop does when it wakes `behind` its schedule (NETC-43, I12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CatchUp {
    /// Ticks due now, run as one pass.
    due: u32,
    /// Of those, the ticks run more than a tick late.
    late: u64,
    /// Ticks skipped by a stall past [`MAX_CATCH_UP`].
    skipped: u64,
}

impl CatchUp {
    fn of(behind: Duration) -> Self {
        let periods = behind.as_nanos() / PERIOD.as_nanos();
        if behind > PERIOD * MAX_CATCH_UP {
            // A stall (the host was descheduled): skip it rather than run a burst.
            return Self {
                due: 1,
                late: 0,
                skipped: periods as u64,
            };
        }
        let due = periods as u32 + 1;
        Self {
            due,
            late: u64::from(due - 1),
            skipped: 0,
        }
    }
}

/// A client's catch-up: `due` ticks as one frame, as the kernel's own frame loop runs a slow
/// frame's ticks, so it sends one input message for them, not one a tick (NETC-43, I12). A
/// frame runs at most [`euc_kernel::MAX_TICKS_PER_ADVANCE`] ticks, so a longer catch-up is a
/// frame per that many. One tick runs as `frames_per_tick` frames, as before.
fn step_client(app: &mut euc_kernel::App, due: u32, frames_per_tick: u32) {
    if due > 1 {
        let mut left = due;
        while left > 0 {
            let k = left.min(euc_kernel::MAX_TICKS_PER_ADVANCE);
            app.step_frames(1, DT * f64::from(k));
            left -= k;
        }
        return;
    }
    let n = frames_per_tick.max(1);
    for _ in 0..n {
        app.step_frames(1, DT / f64::from(n));
    }
}

impl Inner {
    /// Runs `due` ticks: the server one frame a tick, a client one frame for all of them.
    fn step(&mut self, due: u32) {
        if let Some(idle) = self.idle.take() {
            soak::set_idle(idle);
        }
        let due = due.max(1);
        match &mut self.part {
            Part::Server { .. } => {
                for _ in 0..due {
                    self.step_server();
                }
            }
            Part::Client { .. } => self.step_client(due),
        }
        self.tick += u64::from(due);
        let value = self
            .watch
            .as_ref()
            .filter(|w| w.done.is_none())
            .map(|w| self.pawn_axis(w.player, w.axis));
        if let (Some(watch), Some(value)) = (self.watch.as_mut(), value) {
            let ran = self.tick - watch.from;
            if watch.met(value) || ran >= watch.max_ticks {
                watch.done = Some((watch.met(value), value, ran));
            }
        }
    }

    fn step_server(&mut self) {
        match &mut self.part {
            Part::Client { .. } => {}
            Part::Server {
                part,
                clients,
                times,
            } => {
                let started = Instant::now();
                part.app.step_frames(1, DT);
                let us = u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX);
                times.push(us);
                own_pawns(part, *clients);
                if let Some(SoakTrack::Server(track)) = &mut self.soak {
                    track.tick(part, server_tick(part), us);
                }
                keep_newest(&part.records.pawns);
                keep_newest(&part.records.weapons);
                keep_newest(&part.records.projectiles);
            }
        }
    }

    fn step_client(&mut self, due: u32) {
        match &mut self.part {
            Part::Server { .. } => {}
            Part::Client {
                client,
                frames_per_tick,
                settled,
                ready,
                ..
            } => {
                step_client(&mut client.app, due, *frames_per_tick);
                if let Some(SoakTrack::Client(track)) = &mut self.soak {
                    track.tick(client);
                }
                keep_newest(&client.record);
                keep_newest(&client.weapons);
                keep_newest(&client.projectiles);
                keep_last(&client.receipts);
                keep_last(&client.presented);
                keep_last(&client.presented_yaw);
                if !*ready {
                    let synced = client.netcode.clock_sync().is_some_and(|s| s.is_synced());
                    let owns = predicted_pawn(&mut world_of(&client.world)).is_some();
                    if synced && owns {
                        *settled += 1;
                    }
                    if *settled >= SETTLE_TICKS
                        && let Some(newest) = client.netcode.newest_tick()
                    {
                        *poisoned(client.start.lock()) = Some(newest + 5);
                        *ready = true;
                    }
                }
            }
        }
    }

    /// `soak_begin`, `soak_end`, `soak_idle` and `soak_feet` (MCP-23 PR 2b).
    fn soak_call(&mut self, tool: &str, args: &Value) -> Result<Value, ToolError> {
        if tool == "soak_idle" {
            self.idle = Some(args["idle"].as_bool().unwrap_or(true));
            return Ok(json!({ "idle": self.idle }));
        }
        let Some(track) = &mut self.soak else {
            return Err(ToolError::failed(
                "this session is not a soak (scene `soak`)",
            ));
        };
        match (tool, track, &self.part) {
            ("soak_begin", SoakTrack::Server(track), Part::Server { part, .. }) => {
                track.begin(part);
                Ok(json!({ "server_tick": server_tick(part) }))
            }
            ("soak_begin", SoakTrack::Client(track), Part::Client { client, .. }) => {
                let script_start = args["script_start"]
                    .as_u64()
                    .ok_or_else(|| ToolError::invalid("/script_start", "a server tick"))?;
                let snap_m = args["snap_m"].as_f64().unwrap_or(f64::INFINITY);
                track.begin(client, script_start, snap_m);
                Ok(json!({ "script_start": script_start }))
            }
            ("soak_end", SoakTrack::Server(track), Part::Server { part, .. }) => {
                track.end(part);
                Ok(json!({ "server_tick": server_tick(part) }))
            }
            ("soak_end", SoakTrack::Client(track), Part::Client { client, .. }) => {
                track.end(client);
                Ok(json!({}))
            }
            ("soak_feet", _, Part::Server { part, .. }) => {
                Ok(json!({ "feet": records::pawn_feet(&mut world_of(&part.world)) }))
            }
            ("soak_feet", _, Part::Client { client, .. }) => {
                Ok(json!({ "feet": records::pawn_feet(&mut world_of(&client.world)) }))
            }
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }

    /// `soak_obs` (the server's detector rows since the last drain) and `soak_records` (a
    /// side's record; a client's takes the server's `verdicts` and `synthesized_at` for it):
    /// the record lines and the answer.
    fn soak_records(&mut self, tool: &str, args: &Value) -> Result<(Vec<Value>, Value), ToolError> {
        let not_yet = || ToolError::failed("the soak has not ended on this side (soak_end)");
        match (tool, &mut self.soak) {
            ("soak_obs", Some(SoakTrack::Server(track))) => {
                let rows = track.drain_obs();
                Ok((records::obs_lines(&rows), json!({ "rows": rows.len() })))
            }
            ("soak_records", Some(SoakTrack::Server(track))) => {
                let record = track.record().ok_or_else(not_yet)?;
                Ok((
                    records::to_lines(&record, &records::SERVER_LISTS),
                    json!({ "record": "server" }),
                ))
            }
            ("soak_records", Some(SoakTrack::Client(track))) => {
                let verdicts: Vec<(u32, u64)> =
                    euc_verify_scenes::Wire::from_json(&args["verdicts"])
                        .ok_or_else(|| ToolError::invalid("/verdicts", "[[seq, tick], ...]"))?;
                let synthesized_at: Vec<u64> =
                    euc_verify_scenes::Wire::from_json(&args["synthesized_at"])
                        .ok_or_else(|| ToolError::invalid("/synthesized_at", "[tick, ...]"))?;
                if track.measuring() {
                    return Err(not_yet());
                }
                let record = track.record(&verdicts, &synthesized_at);
                Ok((
                    records::to_lines(&record, &records::CLIENT_LISTS),
                    json!({ "record": "client" }),
                ))
            }
            (_, None) => Err(ToolError::failed(
                "this session is not a soak (scene `soak`)",
            )),
            _ => Err(ToolError::failed(format!("`{tool}` is not for this side"))),
        }
    }

    /// `player`'s pawn on this side's axis: the server's pawn for that player, or this client's
    /// own predicted pawn (the host sends a client's `run_until` only to that client).
    fn pawn_axis(&self, player: usize, axis: usize) -> Option<f64> {
        match &self.part {
            Part::Server { part, .. } => {
                let pawn = *part.pawns.get(player)?;
                axis_of(&world_of(&part.world), pawn, axis)
            }
            Part::Client { client, .. } => {
                let mut world = world_of(&client.world);
                let pawn = predicted_pawn(&mut world)?;
                axis_of(&world, pawn, axis)
            }
        }
    }

    fn hash(&self) -> Result<String, ToolError> {
        let world = match &self.part {
            Part::Server { part, .. } => &part.world,
            Part::Client { client, .. } => &client.world,
        };
        state_hash(&world_of(world))
    }

    /// What every answer carries: the tick, this side's hash and when it was taken.
    fn status(&self) -> Result<Value, ToolError> {
        let mut out = json!({
            "tick": self.tick,
            "hash": self.hash()?,
            "late_ticks": self.late_ticks,
            "skipped_ticks": self.skipped_ticks,
        });
        match &self.part {
            Part::Server { part, .. } => {
                out["server_tick"] = server_tick(part).into();
                out["connections"] = poisoned(part.endpoint.lock())
                    .connections()
                    .filter(|c| c.is_connected())
                    .count()
                    .into();
            }
            Part::Client { client, ready, .. } => {
                let connected = poisoned(client._endpoint.lock())
                    .connections()
                    .any(|c| c.is_connected());
                out["connected"] = connected.into();
                out["synced"] = client
                    .netcode
                    .clock_sync()
                    .is_some_and(|s| s.is_synced())
                    .into();
                out["owns_pawn"] = predicted_pawn(&mut world_of(&client.world))
                    .is_some()
                    .into();
                out["ready"] = (*ready).into();
                out["predicted_tick"] = json!(client.netcode.newest_tick());
            }
        }
        Ok(out)
    }

    fn stats(&self) -> Value {
        let mut out = match &self.part {
            Part::Server { part, times, .. } => {
                let endpoint = poisoned(part.endpoint.lock());
                let (mut up, mut down, mut connections) = (0u64, 0u64, 0u64);
                for c in endpoint.connections().filter(|c| c.is_connected()) {
                    up += u64::from(c.stats().send_bytes_per_sec);
                    down += u64::from(c.stats().recv_bytes_per_sec);
                    connections += 1;
                }
                let mut per_thread = [None; 64];
                let threads = endpoint.os_dropped_per_thread(&mut per_thread);
                let socket = endpoint.socket_info().map(|info| {
                    json!({
                        "backend": format!("{:?}", info.backend).to_lowercase(),
                        "io_threads": info.threads,
                        "io_threads_alive": info.threads_alive,
                        "send_buffer_granted": info.send_buffer_granted,
                        "recv_buffer_granted": info.recv_buffer_granted,
                        "os_dropped": info.os_dropped,
                        "os_dropped_per_thread": per_thread[..threads],
                    })
                });
                json!({
                    "connections": connections,
                    "up_bytes_per_s": up,
                    "down_bytes_per_s": down,
                    "tick_time": times.json(),
                    "socket": socket,
                })
            }
            Part::Client {
                client,
                index,
                link,
                ..
            } => {
                let mut row = client_row(client, *index, link);
                row["os_dropped"] = json!(poisoned(client._endpoint.lock())
                    .socket_info()
                    .and_then(|info| info.os_dropped));
                row
            }
        };
        out["late_ticks"] = self.late_ticks.into();
        out["skipped_ticks"] = self.skipped_ticks.into();
        out
    }

    fn observe(&self) -> Result<Value, ToolError> {
        let world = match &self.part {
            Part::Server { part, .. } => &part.world,
            Part::Client { client, .. } => &client.world,
        };
        let pawns = pawn_rows(&mut world_of(world));
        Ok(json!({ "tick": self.tick, "pawns": pawns, "hash": self.hash()? }))
    }

    fn client_call(&mut self, tool: &str, args: &Value) -> Result<Value, ToolError> {
        let Part::Client {
            client,
            index,
            link,
            seed,
            server_port,
            key,
            ..
        } = &mut self.part
        else {
            return Err(ToolError::failed(format!("`{tool}` is a client's call")));
        };
        let mut endpoint = poisoned(client._endpoint.lock());
        match tool {
            "link_set" => {
                let new = LinkArgs::parse(args.get("link"), "/link")?;
                if !endpoint.set_conditioner(&new.conditioner(link_seed(*seed, *index))) {
                    return Err(ToolError::failed(format!(
                        "client {index} has no conditioner in its path"
                    )));
                }
                *link = new;
            }
            "disconnect" => {
                let ids: Vec<_> = endpoint.connections().map(|c| c.id()).collect();
                if ids.is_empty() {
                    return Err(ToolError::failed(format!(
                        "client {index} is not connected"
                    )));
                }
                for id in ids {
                    endpoint.disconnect(id, DisconnectReason::Closed);
                }
            }
            "reconnect" => {
                let nth = reconnect_nth(args)?;
                let now = NetInstant::now();
                let token = harness::udp_token(key, *server_port, *index as u64 + 1, now, nth);
                endpoint.connect(now, token).map_err(|err| {
                    ToolError::failed(format!("client {index} did not connect: {err}"))
                })?;
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
        drop(endpoint);
        self.status()
    }
}

/// A reconnect's `nth`: which connection of its client this is, 1 or more (the first is 0). It
/// seeds the connection's packet keys, so a missing one is an error, never a default that could
/// give two connections the same keys (#440 delta review, N1).
fn reconnect_nth(args: &Value) -> Result<u64, ToolError> {
    args["nth"]
        .as_u64()
        .filter(|&nth| nth >= 1)
        .ok_or_else(|| ToolError::invalid("/nth", "a reconnect needs its `nth`, 1 or more"))
}

/// Drops all but the newest [`KEPT_TICKS`] ticks of a per-tick record.
fn keep_newest<V>(record: &Mutex<std::collections::BTreeMap<u64, V>>) {
    let mut record = poisoned(record.lock());
    while record.len() > KEPT_TICKS {
        record.pop_first();
    }
}

/// Drops all but the newest [`KEPT_TICKS`] rows of a list a client appends to.
fn keep_last<T>(rows: &Mutex<Vec<T>>) {
    let mut rows = poisoned(rows.lock());
    if rows.len() > 2 * KEPT_TICKS {
        let extra = rows.len() - KEPT_TICKS;
        rows.drain(..extra);
    }
}

/// The server's newest simulated tick, as `harness::server_tick` reads a scene's.
fn server_tick(part: &ServerPart) -> u64 {
    poisoned(part.records.weapons.lock())
        .keys()
        .next_back()
        .copied()
        .unwrap_or(0)
}

/// Gives client `k`'s pawn to the connection client id `k + 1` holds, as
/// `Scene::try_connect_and_own` does, again after a reconnect. A connection whose peer is not
/// loopback is closed.
fn own_pawns(part: &mut ServerPart, clients: usize) {
    let mut endpoint = poisoned(part.endpoint.lock());
    let conns: Vec<_> = endpoint
        .connections()
        .filter(|c| c.is_connected())
        .map(|c| (c.client_id(), c.id(), c.remote_addr()))
        .collect();
    let mut world = world_of(&part.world);
    for (client, conn, peer) in conns {
        if !peer.ip().is_loopback() {
            endpoint.disconnect(conn, DisconnectReason::Closed);
            continue;
        }
        let Some(i) = (client.0 as usize).checked_sub(1).filter(|&i| i < clients) else {
            continue;
        };
        let pawn = part.pawns[i];
        if world.get::<Owner>(pawn) != Some(&Owner(conn)) {
            let _ = world.insert(pawn, Owner(conn));
        }
    }
}

/// Builds the part on the stepping thread (the scene's per-thread state lives where it steps),
/// sends back what the host needs, then steps it at 60 Hz until the process exits.
fn step_forever(
    start: Start,
    memory_mb: Option<u64>,
    built: mpsc::Sender<Result<(Arc<Shared>, Value), String>>,
) {
    let part = match start.role {
        Role::Server => ServerPart::build(
            start.clients,
            start.setup,
            Net::Udp {
                server_port: None,
                key: start.key,
            },
        )
        .map(|part| {
            let port = part.port();
            (
                Part::Server {
                    part: Box::new(part),
                    clients: start.clients,
                    times: TickTimes::default(),
                },
                json!({ "role": "server", "port": port, "build": euc_verify_scenes::BUILD_IDENTITY }),
            )
        }),
        Role::Client {
            index,
            server_port,
            link,
            seed,
        } => ClientPart::build(
            index,
            start.setup,
            Net::Udp {
                server_port: Some(server_port),
                key: start.key,
            },
            Some(link.conditioner(link_seed(seed, index))),
            false,
        )
        .map(|client| {
            (
                Part::Client {
                    client: Box::new(client),
                    index,
                    link,
                    seed,
                    server_port,
                    key: start.key,
                    frames_per_tick: start.setup.frames_per_tick,
                    settled: 0,
                    ready: false,
                },
                json!({ "role": "client", "client": index, "build": euc_verify_scenes::BUILD_IDENTITY }),
            )
        }),
    };
    let (part, answer) = match part {
        Ok(built) => built,
        Err(err) => {
            let _ = built.send(Err(err.to_string()));
            return;
        }
    };
    let soak_track = start.soak.then(|| match &part {
        Part::Server { clients, .. } => SoakTrack::Server(Box::new(records::ServerTrack::new(
            *clients,
            soak::take_anticheat(),
        ))),
        Part::Client { index, .. } => {
            SoakTrack::Client(Box::new(records::ClientTrack::new(*index)))
        }
    });
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            part,
            soak: soak_track,
            idle: None,
            tick: 0,
            late_ticks: 0,
            skipped_ticks: 0,
            watch: None,
        }),
        ticked: Condvar::new(),
    });
    if built.send(Ok((Arc::clone(&shared), answer))).is_err() {
        return;
    }
    let began = Instant::now();
    let wall = Duration::from_secs(start.wall_s);
    let mut next = began;
    let mut checked = began;
    loop {
        let now = Instant::now();
        if now < next {
            std::thread::sleep(next - now);
            continue;
        }
        let catch_up = CatchUp::of(now - next);
        {
            let mut inner = shared.lock();
            if catch_up.skipped > 0 {
                inner.skipped_ticks += catch_up.skipped;
                next = now;
            }
            inner.late_ticks += catch_up.late;
            inner.step(catch_up.due);
        }
        shared.ticked.notify_all();
        next += PERIOD * catch_up.due;
        if now.duration_since(checked) >= Duration::from_secs(1) {
            checked = now;
            if let Some(limit) = memory_mb
                && resident_mb(std::process::id()).is_some_and(|mb| mb > limit)
            {
                eprintln!("eucalyptus-session: over its {limit} MB memory limit");
                std::process::exit(EXIT_MEMORY);
            }
            if now.duration_since(began) >= wall {
                eprintln!("eucalyptus-session: the UDP session's wall time is up");
                std::process::exit(EXIT_WALL);
            }
        }
    }
}

/// Waits on the stepping thread until `done` holds or `budget` passes.
fn wait_until(
    shared: &Shared,
    budget: Duration,
    mut done: impl FnMut(&Inner) -> bool,
) -> MutexGuard<'_, Inner> {
    let deadline = Instant::now() + budget;
    let mut inner = shared.lock();
    while !done(&inner) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        inner = poisoned(shared.ticked.wait_timeout(inner, deadline - now)).0;
    }
    inner
}

fn budget(args: &Value) -> Duration {
    Duration::from_secs_f64(args["budget_s"].as_f64().unwrap_or(30.0).clamp(0.0, 600.0))
}

/// One call after the first line.
fn call(shared: &Shared, tool: &str, args: &Value) -> Result<Value, ToolError> {
    match tool {
        "status" => shared.lock().status(),
        "stats" => Ok(shared.lock().stats()),
        "observe" => shared.lock().observe(),
        // Waits until `ticks` more ticks have run here.
        "wait" => {
            let ticks = args["ticks"].as_u64().unwrap_or(1);
            let from = shared.lock().tick;
            let inner = wait_until(shared, budget(args), |inner| inner.tick >= from + ticks);
            let ran = inner.tick - from;
            let mut out = inner.status()?;
            out["ticks_run"] = ran.into();
            out["truncated"] = (ran < ticks).into();
            Ok(out)
        }
        "run_until" => {
            let player = args["player"].as_u64().unwrap_or(0) as usize;
            let axis = args["axis"].as_u64().unwrap_or(0).min(2) as usize;
            {
                let mut inner = shared.lock();
                let watch = Watch {
                    player,
                    axis,
                    above: args["above"].as_f64(),
                    below: args["below"].as_f64(),
                    max_ticks: args["max_ticks"].as_u64().unwrap_or(1),
                    from: inner.tick,
                    done: None,
                };
                // Met already: no tick needs to run.
                let value = inner.pawn_axis(player, axis);
                let met = watch.met(value);
                inner.watch = Some(Watch {
                    done: met.then_some((true, value, 0)),
                    ..watch
                });
            }
            let mut inner = wait_until(shared, budget(args), |inner| {
                inner.watch.as_ref().is_some_and(|w| w.done.is_some())
            });
            let watch = inner.watch.take().expect("set above");
            let mut out = inner.status()?;
            let (met, value, ran, truncated) = match watch.done {
                Some((met, value, ran)) => (met, value, ran, false),
                None => (
                    false,
                    inner.pawn_axis(player, axis),
                    inner.tick - watch.from,
                    true,
                ),
            };
            out["met"] = met.into();
            out["value"] = json!(value);
            out["ticks_run"] = ran.into();
            out["met_at_tick"] = json!(met.then_some(watch.from + ran));
            out["truncated"] = truncated.into();
            Ok(out)
        }
        "link_set" | "disconnect" | "reconnect" => shared.lock().client_call(tool, args),
        "soak_begin" | "soak_end" | "soak_idle" | "soak_feet" => {
            shared.lock().soak_call(tool, args)
        }
        _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
    }
}

/// Serves a UDP session child after its first line, `start`, until stdin closes.
pub(crate) fn serve(start: &Value, memory_mb: Option<u64>) -> Result<(), String> {
    let start = Start::parse(start)?;
    // Watches stdin: the host closing it (or dying) ends this child at once, even mid-run.
    let (lines_in, lines) = mpsc::channel::<String>();
    let _ = euc_platform::spawn_guarded(std::thread::Builder::new(), move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if lines_in.send(line).is_err() {
                break;
            }
        }
        std::process::exit(0);
    });
    let (built_in, built) = mpsc::channel();
    euc_platform::spawn_guarded(
        std::thread::Builder::new().name("net_udp.step".into()),
        move || step_forever(start, memory_mb, built_in),
    )
    .map_err(|err| err.to_string())?;
    let mut stdout = std::io::stdout();
    let mut answer = |result: &Result<ToolOutput, ToolError>| -> Result<(), String> {
        writeln!(stdout, "{}", encode_result(result))
            .and_then(|()| stdout.flush())
            .map_err(|err| err.to_string())
    };
    let shared = match built.recv() {
        Ok(Ok((shared, opened))) => {
            answer(&Ok(opened.into()))?;
            shared
        }
        Ok(Err(why)) => {
            answer(&Err(ToolError::failed(format!(
                "the UDP part did not start: {why}"
            ))))?;
            return Err(why);
        }
        Err(_) => return Err("the UDP part's thread ended".into()),
    };
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = serde_json::from_str(&line).unwrap_or_default();
        let tool = request["tool"].as_str().unwrap_or_default();
        if matches!(tool, "soak_obs" | "soak_records") {
            // Record lines first, then the answer (L6).
            let result = shared.lock().soak_records(tool, &request["args"]);
            let result = match result {
                Ok((lines, value)) => {
                    for record in lines {
                        writeln!(std::io::stdout(), "{}", json!({ "record": record }))
                            .map_err(|err| err.to_string())?;
                    }
                    Ok(value)
                }
                Err(err) => Err(err),
            };
            answer(&result.map(Into::into))?;
            continue;
        }
        answer(&call(&shared, tool, &request["args"]).map(Into::into))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NETC-43 (I12, I13): a child that wakes k ticks behind runs them as one pass, counts
    /// k - 1 of them late, and skips a stall past `MAX_CATCH_UP`.
    #[test]
    fn a_catch_up_runs_as_one_pass() {
        assert_eq!(
            CatchUp::of(PERIOD / 2),
            CatchUp {
                due: 1,
                late: 0,
                skipped: 0
            }
        );
        for k in 1..=12u32 {
            let behind = PERIOD * (k - 1) + PERIOD / 3;
            assert_eq!(
                CatchUp::of(behind),
                CatchUp {
                    due: k,
                    late: u64::from(k - 1),
                    skipped: 0
                },
                "{k}"
            );
        }
        let stall = CatchUp::of(PERIOD * (MAX_CATCH_UP + 5));
        assert_eq!((stall.due, stall.late, stall.skipped), (1, 0, 65));
    }

    /// NETC-43 (I12, I13): a client's catch-up of k ticks is one frame, so its netcode sends
    /// one message: the frame's phases run once, its ticks k times. One tick still runs as
    /// `frames_per_tick` frames.
    #[test]
    fn a_client_catch_up_is_one_frame() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let mut app = euc_kernel::App::new(euc_kernel::AppDesc {
            tick_rate: 60,
            ..euc_kernel::AppDesc::default()
        })
        .unwrap();
        let sends = Arc::new(AtomicU32::new(0));
        let ticks = Arc::new(AtomicU32::new(0));
        let (s, t) = (Arc::clone(&sends), Arc::clone(&ticks));
        app.frame_loop_mut().add_phase_callback(
            euc_kernel::FramePhase::NetSend,
            0,
            "test.sends",
            move |_| {
                s.fetch_add(1, Ordering::Relaxed);
            },
        );
        app.frame_loop_mut().add_phase_callback(
            euc_kernel::FramePhase::Tick,
            0,
            "test.ticks",
            move |_| {
                t.fetch_add(1, Ordering::Relaxed);
            },
        );
        step_client(&mut app, 1, 1);
        assert_eq!(
            (sends.load(Ordering::Relaxed), ticks.load(Ordering::Relaxed)),
            (1, 1)
        );
        for (k, frames) in [(4u32, 1u32), (8, 1), (12, 2), (20, 3)] {
            let (s0, t0) = (sends.load(Ordering::Relaxed), ticks.load(Ordering::Relaxed));
            step_client(&mut app, k, 1);
            assert_eq!(sends.load(Ordering::Relaxed) - s0, frames, "{k}");
            assert_eq!(ticks.load(Ordering::Relaxed) - t0, k, "{k}");
        }
        let s0 = sends.load(Ordering::Relaxed);
        step_client(&mut app, 1, 4);
        assert_eq!(
            sends.load(Ordering::Relaxed) - s0,
            4,
            "a tick drawn as four frames"
        );
    }

    #[test]
    fn a_reconnect_needs_its_nth() {
        for args in [
            json!({}),
            json!({ "nth": 0 }),
            json!({ "nth": "1" }),
            json!({ "nth": -1 }),
        ] {
            assert!(reconnect_nth(&args).is_err(), "{args}");
        }
        assert_eq!(reconnect_nth(&json!({ "nth": 3 })).unwrap(), 3);
    }

    #[test]
    fn a_record_keeps_only_its_newest_ticks() {
        let record = Mutex::new((0..KEPT_TICKS as u64 + 50).map(|t| (t, t)).collect());
        keep_newest(&record);
        let record = record.into_inner().unwrap();
        assert_eq!(record.len(), KEPT_TICKS);
        assert_eq!(record.first_key_value(), Some((&50, &50)));
    }

    #[test]
    fn a_list_keeps_at_most_twice_its_bound() {
        let rows = Mutex::new((0..2 * KEPT_TICKS).collect::<Vec<_>>());
        keep_last(&rows);
        assert_eq!(poisoned(rows.lock()).len(), 2 * KEPT_TICKS);
        poisoned(rows.lock()).push(2 * KEPT_TICKS);
        keep_last(&rows);
        let rows = rows.into_inner().unwrap();
        assert_eq!(rows.len(), KEPT_TICKS);
        assert_eq!(rows[0], KEPT_TICKS + 1);
        assert_eq!(*rows.last().unwrap(), 2 * KEPT_TICKS);
    }
}
