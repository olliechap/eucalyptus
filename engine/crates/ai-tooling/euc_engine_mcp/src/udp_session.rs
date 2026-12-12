//! The UDP form of a networked session (MCP-23), as the `netsim_*` tools serve it: `netsim_open`
//! with `transport: "udp"` on `eucalyptus-mcp serve` starts a server and one child per client,
//! each an `eucalyptus-session`, over real UDP sockets on 127.0.0.1. The host side, from the
//! key draw to killing and reaping the children, is the shared runtime in
//! `euc_verify_scenes::udp`, which the net soak also uses (PR 2 layering addendum, L1); this
//! module keeps the tools' answers and the call log.
//!
//! - **Same tools, wall-clock semantics.** The session free-runs from open. `session_step(n)`
//!   waits until the server has run `n` more ticks (or `mcp.netsim_udp_call_wait_s` passes and
//!   says `truncated`) and answers with the ticks run. `netsim_run_until`'s condition is checked
//!   on every tick in the child that owns the view. Every result says `clock: "wall"`, and the
//!   state hashes it carries are marked `deterministic: false`, each with the tick it was taken
//!   at. `replay_calls`, `session_snapshot` and `session_restore` are refused.
//! - **The key.** Each session draws a 32-byte connect key from the OS and gives it to its
//!   children on their first stdin line only: never in an argument, the environment, the call
//!   log, the audit, a result or a message.
//! - **Ports.** The OS picks them; the server child answers with its port and the host passes
//!   it to each client as a number. No tool argument names an address or a port, and no result
//!   carries one.
//! - **Cleanup.** Every child is killed and reaped when the session closes, when the open fails
//!   (including its time limit), when a child dies (which ends the session), and when the host
//!   drops. A child whose stdin closes exits at once, so none outlives a killed host.

use std::time::{Duration, Instant};

use euc_agent_surface::ToolError;
use euc_verify_scenes::udp::{self, UdpConfig, UdpError, UdpScene};
use serde_json::{json, Value};

use crate::net_session::{parse_link, LinkArgs, OpenArgs, Side, MAX_NET_STEP, SNAPSHOT_WP};
use crate::process::ProcessConfig;
use crate::sessions::RecordedCall;

/// Why a UDP session's call log does not replay.
pub(crate) const NO_REPLAY: &str = "a networked session over UDP runs on the wall clock and \
    is not deterministic, so its call log does not replay; open it with transport `loopback` \
    for a session that replays to the same state hash";

/// A UDP networked session as the `netsim_*` tools see it: the shared runtime's session
/// (`euc_verify_scenes::udp`, which owns the children and kills and reaps them as it drops),
/// with the call log and what the tools answer.
pub(crate) struct UdpSession {
    rt: udp::UdpSession,
    scene: &'static str,
    /// The scene arguments, as the call log gives them: no port and no key.
    open: Value,
    links: Vec<LinkArgs>,
    connected: Vec<bool>,
    reconnects: u64,
    log: Vec<RecordedCall>,
    /// The session's children's places in the server's budget (MCP-30).
    _permit: crate::process::ChildPermit,
    /// The server child's tick when the open finished; `tick` counts from it.
    t0: u64,
    /// The newest tick, from the last answer.
    tick: u64,
}

/// A child's error answer as the tool error it was.
fn answer_error(err: &Value) -> ToolError {
    crate::process::decode_result(&json!({ "error": err }))
        .err()
        .unwrap_or_else(|| ToolError::failed(String::new()))
}

/// How the runtime's errors read through the tools, as before the runtime moved.
fn tool_error(err: UdpError) -> ToolError {
    match err {
        UdpError::Answer(err) => answer_error(&err),
        other => ToolError::failed(other.to_string()),
    }
}

fn rt_side(side: Side) -> udp::Side {
    match side {
        Side::Server => udp::Side::Server,
        Side::Client(i) => udp::Side::Client(i),
    }
}

/// Opens a UDP networked session. The caller has checked the server-wide caps.
pub(crate) fn open(
    config: &ProcessConfig,
    id: &str,
    args: &Value,
) -> Result<(UdpSession, Value), ToolError> {
    if args["mode"] == "in_process" {
        return Err(ToolError::invalid(
            "/mode",
            "a networked session over UDP runs in child processes; `in_process` is for the \
             loopback form",
        ));
    }
    let OpenArgs {
        clients,
        seed,
        link,
        scene,
        ..
    } = OpenArgs::parse(args)?;
    let scene_arg = args["scene"].as_str().unwrap_or("course");
    let memory_mb = args["memory_mb"].as_u64().unwrap_or(config.memory_mb);
    let wall_s = args["wall_s"].as_u64().unwrap_or(config.wall_s);
    // The server child and one per client, taken before any starts.
    let permit = config.budget.take(1 + clients)?;
    let rt = udp::UdpSession::open(
        &config.launcher(),
        &UdpConfig {
            open_budget: Duration::from_secs(config.udp_open_budget_s),
            call_wait: Duration::from_secs(config.udp_call_wait_s),
            memory_mb,
            wall_s,
        },
        &UdpScene {
            scene: scene_arg.to_string(),
            clients,
            link: link.json(),
            seed,
            web: None,
        },
    )
    .map_err(tool_error)?;
    let failed = |why: String| ToolError::failed(format!("the UDP session did not start: {why}"));
    let mut open = args.clone();
    for key in ["mode", "id", "memory_mb", "wall_s"] {
        open.as_object_mut().map(|o| o.remove(key));
    }
    open["transport"] = "udp".into();
    let mut session = UdpSession {
        rt,
        scene,
        open,
        links: vec![link; clients],
        connected: vec![true; clients],
        reconnects: 0,
        log: Vec::new(),
        _permit: permit,
        t0: 0,
        tick: 0,
    };
    let status = session.status(id).map_err(|why| failed(why.to_string()))?;
    session.t0 = status["server_tick_since_start"].as_u64().unwrap_or(0);
    let mut out = session.status(id).map_err(|why| failed(why.to_string()))?;
    out["tick_hz"] = 60.into();
    out["scene"] = scene.into();
    out["clients"] = clients.into();
    out["seed"] = seed.into();
    out["link"] = link.json();
    out["sides"] = json!(std::iter::once("server".to_string())
        .chain((0..clients).map(|i| format!("client:{i}")))
        .collect::<Vec<_>>());
    out["process"] = json!({
        "server_pid": session.rt.server_pid(),
        "client_pids": session.rt.client_pids(),
        "memory_mb": memory_mb,
        "wall_s": wall_s,
    });
    Ok((session, out))
}

/// A call's outcome: an error for the caller, or the session is over.
pub(crate) enum Failure {
    Call(ToolError),
    /// A child died or was stopped; the session ends with this reason.
    Ended(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Call(err) => write!(f, "{err}"),
            Self::Ended(why) => write!(f, "its {why}"),
        }
    }
}

impl From<ToolError> for Failure {
    fn from(err: ToolError) -> Self {
        Self::Call(err)
    }
}

impl From<UdpError> for Failure {
    fn from(err: UdpError) -> Self {
        match err {
            UdpError::Ended(why) => Self::Ended(why),
            other => Self::Call(tool_error(other)),
        }
    }
}

impl UdpSession {
    /// Why the session is over without a call on it: its wall time passed or one of its
    /// children exited. `None` while it runs.
    pub(crate) fn ended(&mut self) -> Option<String> {
        self.rt.ended()
    }

    fn n(&self) -> usize {
        self.rt.clients()
    }

    fn ask(&mut self, side: Side, tool: &str, args: &Value) -> Result<Value, Failure> {
        Ok(self.rt.ask(rt_side(side), tool, args)?)
    }

    /// Every side's status: the server's tick and every side's hash, each with its tick.
    fn status(&mut self, id: &str) -> Result<Value, Failure> {
        let server = self.ask(Side::Server, "status", &json!({}))?;
        let answers = self.rt.ask_clients("status", &json!({}));
        let mut hashes = serde_json::Map::new();
        let mut hash_ticks = serde_json::Map::new();
        hashes.insert("server".into(), server["hash"].clone());
        hash_ticks.insert("server".into(), server["server_tick"].clone());
        for (i, answer) in answers.into_iter().enumerate() {
            let status = answer?;
            hashes.insert(format!("client:{i}"), status["hash"].clone());
            hash_ticks.insert(format!("client:{i}"), status["predicted_tick"].clone());
        }
        let since_start = server["tick"].as_u64().unwrap_or(0);
        self.tick = since_start.saturating_sub(self.t0);
        Ok(json!({
            "session": id,
            "transport": "udp",
            "clock": "wall",
            "tick": self.tick,
            "server_tick": server["server_tick"],
            "server_tick_since_start": since_start,
            "hashes": hashes,
            "hash_ticks": hash_ticks,
            "deterministic": false,
        }))
    }

    fn record(&mut self, tick: u64, tool: &str, args: &Value) {
        self.log.push(RecordedCall {
            tick,
            tool: tool.to_string(),
            args: args.clone(),
        });
    }

    fn client_arg(&self, args: &Value) -> Result<usize, ToolError> {
        match args["client"].as_u64() {
            Some(i) if (i as usize) < self.n() => Ok(i as usize),
            _ => Err(ToolError::invalid(
                "/client",
                format!("must be a client from 0 to {}", self.n() - 1),
            )),
        }
    }

    /// A `session_*` tool on this session. `Ok(None)` for `session_close`: the caller drops it.
    pub(crate) fn session_tool(
        &mut self,
        id: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Option<Value>, Failure> {
        match tool {
            "session_step" => {
                let ticks = args["ticks"].as_u64().unwrap_or(1);
                if ticks == 0 || ticks > MAX_NET_STEP {
                    return Err(ToolError::invalid(
                        "/ticks",
                        format!("a networked session steps 1 to {MAX_NET_STEP} ticks a call"),
                    )
                    .into());
                }
                let at = self.tick;
                let waited = self.ask(
                    Side::Server,
                    "wait",
                    &json!({ "ticks": ticks, "budget_s": self.rt.call_wait().as_secs_f64() }),
                )?;
                let ran = waited["ticks_run"].as_u64().unwrap_or(0);
                self.record(at, tool, &json!({ "session": id, "ticks": ticks }));
                let mut out = self.status(id)?;
                out["ticks_run"] = ran.into();
                out["truncated"] = (ran < ticks).into();
                Ok(Some(out))
            }
            "session_call_log" => {
                let mut out = self.status(id)?;
                out["open_tool"] = "netsim_open".into();
                out["open"] = self.open.clone();
                out["hash"] = out["hashes"]["server"].clone();
                out["calls"] = json!(self.log);
                out["replay"] = NO_REPLAY.into();
                Ok(Some(out))
            }
            "session_close" => Ok(None),
            "session_snapshot" | "session_restore" => Err(ToolError::failed(format!(
                "a networked session has no snapshot ({SNAPSHOT_WP}), and one over UDP runs on \
                 the wall clock: {NO_REPLAY}"
            ))
            .into()),
            _ => Err(ToolError::failed(format!(
                "`{tool}` does not work on a networked session; see the netsim_* tools"
            ))
            .into()),
        }
    }

    /// A `netsim_*` tool on this session, but `netsim_open` and `netsim_close`.
    pub(crate) fn netsim_tool(
        &mut self,
        id: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value, Failure> {
        match tool {
            "netsim_stats" => {
                let server = self.ask(Side::Server, "stats", &json!({}))?;
                let mut clients = Vec::new();
                for answer in self.rt.ask_clients("stats", &json!({})) {
                    clients.push(answer?);
                }
                let status = self.status(id)?;
                Ok(json!({
                    "session": id,
                    "scene": self.scene,
                    "transport": "udp",
                    "clock": "wall",
                    "tick": status["tick"],
                    "server_tick": status["server_tick"],
                    "server": server,
                    "clients": clients,
                }))
            }
            "netsim_observe" => {
                let side = Side::parse(args["side"].as_str(), self.n())?;
                let seen = self.ask(side, "observe", &json!({}))?;
                let status = self.status(id)?;
                let name = side_name(side);
                Ok(json!({
                    "session": id,
                    "side": name,
                    "transport": "udp",
                    "clock": "wall",
                    "tick": status["tick"],
                    "pawns": seen["pawns"],
                    "hash": seen["hash"],
                    "hash_tick": status["hash_ticks"][&name],
                    "deterministic": false,
                }))
            }
            "netsim_link_set" => {
                let link = parse_link(args.get("link"), "/link")?;
                let clients: Vec<usize> = match args.get("client") {
                    None => (0..self.n()).collect(),
                    Some(_) => vec![self.client_arg(args)?],
                };
                for &client in &clients {
                    self.ask(
                        Side::Client(client),
                        "link_set",
                        &json!({ "link": link.json() }),
                    )?;
                    self.links[client] = link;
                }
                self.record(self.tick, tool, args);
                Ok(json!({
                    "session": id, "clients": clients, "link": link.json(), "tick": self.tick,
                    "transport": "udp", "clock": "wall",
                }))
            }
            "netsim_disconnect" => {
                let client = self.client_arg(args)?;
                if !self.connected[client] {
                    return Err(
                        ToolError::failed(format!("client {client} is not connected")).into(),
                    );
                }
                self.ask(Side::Client(client), "disconnect", &json!({}))?;
                self.connected[client] = false;
                self.record(self.tick, tool, args);
                Ok(json!({
                    "session": id, "client": client, "tick": self.tick,
                    "transport": "udp", "clock": "wall",
                }))
            }
            "netsim_reconnect" => {
                let client = self.client_arg(args)?;
                if self.connected[client] {
                    return Err(ToolError::failed(format!("client {client} is connected")).into());
                }
                let at = self.tick;
                self.reconnects += 1;
                self.ask(
                    Side::Client(client),
                    "reconnect",
                    &json!({ "nth": self.reconnects }),
                )?;
                let by = Instant::now() + self.rt.call_wait();
                loop {
                    let status = self.ask(Side::Client(client), "status", &json!({}))?;
                    if status["connected"] == true && status["owns_pawn"] == true {
                        break;
                    }
                    if Instant::now() >= by {
                        return Err(ToolError::failed(format!(
                            "client {client} did not connect and predict its pawn within {} s",
                            self.rt.call_wait().as_secs()
                        ))
                        .into());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                self.connected[client] = true;
                self.record(at, tool, args);
                let mut out = self.status(id)?;
                out["client"] = client.into();
                out["ticks_run"] = self.tick.saturating_sub(at).into();
                Ok(out)
            }
            "netsim_run_until" => {
                let player = args["player"].as_u64().unwrap_or(0) as usize;
                if player >= self.n() {
                    return Err(ToolError::invalid(
                        "/player",
                        format!("must be a player from 0 to {}", self.n() - 1),
                    )
                    .into());
                }
                let side = match args["side"].as_str() {
                    Some("client") => Side::Client(player),
                    _ => Side::Server,
                };
                let axis = match args["axis"].as_str() {
                    Some("x") => 0,
                    Some("y") => 1,
                    _ => 2,
                };
                let (above, below) = (args["above"].as_f64(), args["below"].as_f64());
                if above.is_some() == below.is_some() {
                    return Err(ToolError::invalid(
                        "/above",
                        "give exactly one of `above` and `below`",
                    )
                    .into());
                }
                let at = self.tick;
                let watched = self.ask(
                    side,
                    "run_until",
                    &json!({
                        "player": player,
                        "axis": axis,
                        "above": above,
                        "below": below,
                        "max_ticks": args["max_ticks"].as_u64().unwrap_or(1).min(MAX_NET_STEP),
                        "budget_s": self.rt.call_wait().as_secs_f64(),
                    }),
                )?;
                self.record(at, tool, args);
                let mut out = self.status(id)?;
                for key in ["met", "value", "ticks_run", "met_at_tick", "truncated"] {
                    out[key] = watched[key].clone();
                }
                out["checked_on"] = side_name(side).into();
                Ok(out)
            }
            _ => Err(ToolError::failed(format!("`{tool}` has no handler")).into()),
        }
    }
}

fn side_name(side: Side) -> String {
    rt_side(side).name()
}
