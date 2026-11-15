//! The UDP form of a networked session (MCP-23), on the host: `netsim_open` with
//! `transport: "udp"` on `eucalyptus-mcp serve` starts a server and one child per client, each
//! an `eucalyptus-session` from the process launcher, over real UDP sockets on 127.0.0.1.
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

use euc_agent_surface::{ToolError, ToolOutput};
use euc_transport::Key;
use serde_json::{json, Value};

use crate::net_session::{LinkArgs, OpenArgs, Side, MAX_NET_STEP, SNAPSHOT_WP};
use crate::net_udp::key_hex;
use crate::process::{Child, ProcessConfig};
use crate::sessions::RecordedCall;

/// Why a UDP session's call log does not replay.
pub(crate) const NO_REPLAY: &str = "a networked session over UDP runs on the wall clock and \
    is not deterministic, so its call log does not replay; open it with transport `loopback` \
    for a session that replays to the same state hash";

/// The children of a session being opened: every one is killed if the open does not finish,
/// whether it returns an error or panics.
#[derive(Default)]
struct Opening(Vec<Child>);

impl Drop for Opening {
    fn drop(&mut self) {
        for child in &mut self.0 {
            child.kill();
        }
    }
}

pub(crate) struct UdpSession {
    server: Child,
    clients: Vec<Child>,
    scene: &'static str,
    /// The scene arguments, as the call log gives them: no port and no key.
    open: Value,
    links: Vec<LinkArgs>,
    connected: Vec<bool>,
    reconnects: u64,
    log: Vec<RecordedCall>,
    deadline: Instant,
    memory_mb: u64,
    call_wait: Duration,
    /// The server child's tick when the open finished; `tick` counts from it.
    t0: u64,
    /// The newest tick, from the last answer.
    tick: u64,
}

impl Drop for UdpSession {
    fn drop(&mut self) {
        self.server.kill();
        for child in &mut self.clients {
            child.kill();
        }
    }
}

/// A child's answer: the value, or the call's error, or why the child is gone.
type Answer = Result<Result<ToolOutput, ToolError>, String>;

fn value(answer: Result<ToolOutput, ToolError>) -> Result<Value, ToolError> {
    answer.map(|output| output.value)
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
    let deadline = Instant::now() + Duration::from_secs(wall_s);
    let budget = Duration::from_secs(config.udp_open_budget_s);
    let by = (Instant::now() + budget).min(deadline);
    let key = Key::random()
        .map_err(|_| ToolError::failed("the OS gave no random bytes for the session key"))?;
    #[cfg(feature = "test-hooks")]
    test_hooks::record(&key);
    let failed = |why: String| ToolError::failed(format!("the UDP session did not start: {why}"));
    let start = |role: Value| {
        let mut line = json!({
            "role": role["role"],
            "clients": clients,
            "scene": scene_arg,
            "key": key_hex(&key),
            "wall_s": wall_s,
        });
        if let Some(fields) = role.as_object() {
            for (k, v) in fields {
                line[k] = v.clone();
            }
        }
        json!({ "net_udp": line })
    };
    let pool_key = (None, memory_mb);
    let mut opening = Opening::default();

    // The server first: its answer is the port the OS gave it.
    let mut server = Child::spawn(config, &pool_key)?;
    let sent = server.send(&start(json!({ "role": "server" })));
    opening.0.push(server);
    sent.map_err(failed)?;
    let port = value(opening.0[0].receive(by, memory_mb).map_err(failed)?)?["port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p != 0)
        .ok_or_else(|| failed("the server gave no port".into()))?;

    // Every client, then every answer.
    for i in 0..clients {
        let mut child = Child::spawn(config, &pool_key)?;
        let sent = child.send(&start(json!({
            "role": "client",
            "client": i,
            "server_port": port,
            "link": link.json(),
            "seed": seed,
        })));
        opening.0.push(child);
        sent.map_err(failed)?;
    }
    for child in &mut opening.0[1..] {
        value(child.receive(by, memory_mb).map_err(failed)?)?;
    }

    // Until every client is connected, synced, predicting its pawn and running its script.
    loop {
        let statuses = gather(&mut opening.0[1..], "status", &json!({}), by, memory_mb);
        let mut ready = true;
        for status in statuses {
            ready &= value(status.map_err(failed)?)?["ready"] == true;
        }
        if ready {
            break;
        }
        if Instant::now() >= by {
            return Err(failed(format!(
                "not every client was connected, synced and predicting its pawn within \
                 {} s (mcp.netsim_udp_open_budget_s)",
                budget.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let mut children = std::mem::take(&mut opening.0).into_iter();
    let server = children.next().expect("the server");
    let mut open = args.clone();
    for key in ["mode", "id", "memory_mb", "wall_s"] {
        open.as_object_mut().map(|o| o.remove(key));
    }
    open["transport"] = "udp".into();
    let mut session = UdpSession {
        server,
        clients: children.collect(),
        scene,
        open,
        links: vec![link; clients],
        connected: vec![true; clients],
        reconnects: 0,
        log: Vec::new(),
        deadline,
        memory_mb,
        call_wait: Duration::from_secs(config.udp_call_wait_s),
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
        "server_pid": session.server.pid(),
        "client_pids": session.clients.iter().map(Child::pid).collect::<Vec<_>>(),
        "memory_mb": memory_mb,
        "wall_s": wall_s,
    });
    Ok((session, out))
}

/// Sends one call to each child, then waits for every answer, in order.
fn gather(
    children: &mut [Child],
    tool: &str,
    args: &Value,
    deadline: Instant,
    memory_mb: u64,
) -> Vec<Answer> {
    let line = json!({ "tool": tool, "args": args });
    let sent: Vec<Result<(), String>> = children.iter_mut().map(|c| c.send(&line)).collect();
    children
        .iter_mut()
        .zip(sent)
        .map(|(child, sent)| {
            sent?;
            child.receive(deadline, memory_mb)
        })
        .collect()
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

impl UdpSession {
    /// Why the session is over without a call on it: its wall time passed or one of its
    /// children exited. `None` while it runs.
    pub(crate) fn ended(&mut self) -> Option<String> {
        if Instant::now() >= self.deadline {
            return Some("wall time passed".into());
        }
        if let Some(why) = self.server.exited() {
            return Some(format!("server {why}"));
        }
        self.clients
            .iter_mut()
            .enumerate()
            .find_map(|(i, child)| child.exited().map(|why| format!("client:{i} {why}")))
    }

    fn n(&self) -> usize {
        self.clients.len()
    }

    /// A deadline for one call: the call wait and a little to answer, within the session's
    /// wall time.
    fn call_deadline(&self) -> Instant {
        (Instant::now() + self.call_wait + Duration::from_secs(10)).min(self.deadline)
    }

    fn ask(&mut self, side: Side, tool: &str, args: &Value) -> Result<Value, Failure> {
        let (deadline, memory_mb) = (self.call_deadline(), self.memory_mb);
        let child = match side {
            Side::Server => &mut self.server,
            Side::Client(i) => &mut self.clients[i],
        };
        let answer = child
            .call(tool, args, deadline, memory_mb)
            .map_err(|why| Failure::Ended(format!("{} {why}", side_name(side))))?;
        Ok(value(answer)?)
    }

    /// Every side's status: the server's tick and every side's hash, each with its tick.
    fn status(&mut self, id: &str) -> Result<Value, Failure> {
        let server = self.ask(Side::Server, "status", &json!({}))?;
        let (deadline, memory_mb) = (self.call_deadline(), self.memory_mb);
        let answers = gather(&mut self.clients, "status", &json!({}), deadline, memory_mb);
        let mut hashes = serde_json::Map::new();
        let mut hash_ticks = serde_json::Map::new();
        hashes.insert("server".into(), server["hash"].clone());
        hash_ticks.insert("server".into(), server["server_tick"].clone());
        for (i, answer) in answers.into_iter().enumerate() {
            let status = value(answer.map_err(|why| Failure::Ended(format!("client:{i} {why}")))?)?;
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
                    &json!({ "ticks": ticks, "budget_s": self.call_wait.as_secs_f64() }),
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
                let (deadline, memory_mb) = (self.call_deadline(), self.memory_mb);
                let mut clients = Vec::new();
                for (i, answer) in
                    gather(&mut self.clients, "stats", &json!({}), deadline, memory_mb)
                        .into_iter()
                        .enumerate()
                {
                    let row =
                        value(answer.map_err(|why| Failure::Ended(format!("client:{i} {why}")))?)?;
                    clients.push(row);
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
                let link = LinkArgs::parse(args.get("link"), "/link")?;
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
                let by = Instant::now() + self.call_wait;
                loop {
                    let status = self.ask(Side::Client(client), "status", &json!({}))?;
                    if status["connected"] == true && status["owns_pawn"] == true {
                        break;
                    }
                    if Instant::now() >= by {
                        return Err(ToolError::failed(format!(
                            "client {client} did not connect and predict its pawn within {} s",
                            self.call_wait.as_secs()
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
                        "budget_s": self.call_wait.as_secs_f64(),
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
    match side {
        Side::Server => "server".into(),
        Side::Client(i) => format!("client:{i}"),
    }
}

/// Tests only (`test-hooks`, MCP-23 #440 review F3): the session keys the OS gave, recorded as
/// they are drawn. Observing changes nothing on the path the key takes.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod test_hooks {
    use std::sync::Mutex;

    use euc_transport::Key;

    static KEYS: Mutex<Vec<Key>> = Mutex::new(Vec::new());

    pub(crate) fn record(key: &Key) {
        KEYS.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(*key);
    }

    /// Every key drawn in this process since the last call, oldest first.
    pub fn take_session_keys() -> Vec<Key> {
        std::mem::take(
            &mut *KEYS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}
