//! Process sessions (MCP-06): a session whose world runs in a child `eucalyptus-session`
//! process, so a game plugin's panic, a runaway world or a leak ends that session and never the
//! server.
//!
//! The server keeps a pool of warm children per game plugin and memory limit
//! (`mcp.session_pool_size`), so an agent or gate skips the child's start. A child serves one
//! session at a time and goes back to the pool when the session closes. Each call on a process
//! session is forwarded to its child as one JSON line, and the child answers with one line. The
//! server stops a child that passes its session's wall time or memory limit, and kills every
//! child it started when it drops; a child also exits when its stdin closes, so none outlives a
//! killed server.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_agent_surface::{
    CallContext, CallRouter, Image, Permission, Registry, ToolError, ToolOutput,
};
use euc_reflect::settings::Values;
use serde_json::{json, Value};

use crate::sessions::{RecordedCall, SessionStore};

/// How process sessions start and what limits they get, from the project's `mcp.*` values.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessConfig {
    /// The `eucalyptus-session` binary each child runs.
    pub exe: PathBuf,
    /// The project root, passed to each child.
    pub root: PathBuf,
    /// Warm children kept per game plugin and memory limit (`mcp.session_pool_size`).
    pub pool_size: usize,
    /// Wall time of a session that sets none (`mcp.session_default_wall_s`).
    pub wall_s: u64,
    /// Memory limit of a session that sets none (`mcp.session_default_memory_mb`).
    pub memory_mb: u64,
    /// Deterministic job workers of each child's world (`mcp.deterministic_workers`).
    pub workers: usize,
    /// Wall time a UDP networked session gets to start (`mcp.netsim_udp_open_budget_s`).
    pub udp_open_budget_s: u64,
    /// Wall time one call on a UDP networked session waits for ticks
    /// (`mcp.netsim_udp_call_wait_s`).
    pub udp_call_wait_s: u64,
    /// UDP networked sessions open at once (`mcp.netsim_udp_max_sessions`), at most
    /// [`MAX_UDP_SESSIONS`].
    pub udp_max_sessions: usize,
}

/// The most networked sessions over UDP one server runs at once (MCP-23, C17): a safety limit
/// set in review, since each runs a child for its server and one for each client (up to 33
/// processes). `mcp.netsim_udp_max_sessions` can only lower it (0 refuses UDP sessions).
pub const MAX_UDP_SESSIONS: usize = 1;

impl ProcessConfig {
    /// The project's values from `config/engine-mcp.ron` under `root`, with the settings'
    /// defaults for the ones it leaves unset.
    pub fn load(root: &Path, exe: PathBuf) -> Self {
        let values = std::fs::read_to_string(root.join(crate::studio::LinkSettings::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .unwrap_or_default();
        let int = |key: &str, min: u64, max: u64, default: u64| {
            values
                .get(key)
                .and_then(|value| value.as_f64())
                .filter(|value| value.is_finite())
                .map_or(default, |value| (value.max(0.0) as u64).clamp(min, max))
        };
        Self {
            exe,
            root: root.to_path_buf(),
            pool_size: int("mcp.session_pool_size", 0, 64, 4) as usize,
            wall_s: int("mcp.session_default_wall_s", 10, 86_400, 900),
            memory_mb: int("mcp.session_default_memory_mb", 256, 131_072, 4096),
            workers: int("mcp.deterministic_workers", 1, 64, 4) as usize,
            udp_open_budget_s: int("mcp.netsim_udp_open_budget_s", 5, 600, 30),
            udp_call_wait_s: int("mcp.netsim_udp_call_wait_s", 1, 600, 30),
            udp_max_sessions: int(
                "mcp.netsim_udp_max_sessions",
                0,
                MAX_UDP_SESSIONS as u64,
                MAX_UDP_SESSIONS as u64,
            ) as usize,
        }
    }

    /// The config for `eucalyptus-mcp serve`: children run the `eucalyptus-session` built
    /// beside it, or the binary `EUCALYPTUS_SESSION_EXE` names. `None` when there is neither,
    /// as in a test or the studio, which then run sessions in process only.
    pub fn for_server(root: &Path) -> Option<Self> {
        let exe = match std::env::var_os("EUCALYPTUS_SESSION_EXE") {
            Some(exe) => PathBuf::from(exe),
            None => std::env::current_exe().ok()?.with_file_name(format!(
                "eucalyptus-session{}",
                std::env::consts::EXE_SUFFIX
            )),
        };
        exe.is_file().then(|| Self::load(root, exe))
    }
}

/// The game plugin and memory limit a warm child was started with.
pub(crate) type PoolKey = (Option<PathBuf>, u64);

/// One `eucalyptus-session` child.
pub(crate) struct Child {
    process: std::process::Child,
    stdin: ChildStdin,
    /// The child's stdout, a line at a time; disconnected when the child exits.
    lines: Receiver<String>,
}

impl Child {
    pub(crate) fn spawn(config: &ProcessConfig, key: &PoolKey) -> Result<Self, ToolError> {
        let mut command = Command::new(&config.exe);
        command
            .arg("--root")
            .arg(&config.root)
            .args(["--memory-mb", &key.1.to_string()])
            .args(["--workers", &config.workers.to_string()]);
        if let Some(plugin) = &key.0 {
            command.arg("--plugin").arg(plugin);
        }
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| {
                ToolError::failed(format!(
                    "could not start {} for a process session: {err}",
                    config.exe.display()
                ))
            })?;
        let stdin = process.stdin.take().expect("stdin is piped");
        let stdout = process.stdout.take().expect("stdout is piped");
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            process,
            stdin,
            lines,
        })
    }

    pub(crate) fn pid(&self) -> u32 {
        self.process.id()
    }

    /// Runs one call in the child. `Err` when the child is gone or had to be stopped; the child
    /// is then dead and reaped.
    pub(crate) fn call(
        &mut self,
        tool: &str,
        args: &Value,
        deadline: Instant,
        memory_mb: u64,
    ) -> Result<Result<ToolOutput, ToolError>, String> {
        self.send(&json!({ "tool": tool, "args": args }))?;
        self.receive(deadline, memory_mb)
    }

    /// Writes one line to the child. `Err` when the child is gone; it is then reaped.
    pub(crate) fn send(&mut self, line: &Value) -> Result<(), String> {
        if writeln!(self.stdin, "{line}")
            .and_then(|()| self.stdin.flush())
            .is_err()
        {
            return Err(self.ended());
        }
        Ok(())
    }

    /// Waits for the child's answer to the line sent last, stopping the child past `deadline`
    /// or `memory_mb`.
    pub(crate) fn receive(
        &mut self,
        deadline: Instant,
        memory_mb: u64,
    ) -> Result<Result<ToolOutput, ToolError>, String> {
        loop {
            match self.lines.recv_timeout(Duration::from_millis(100)) {
                // Anything else on stdout, such as a game's `println!`, is passed to stderr.
                Ok(line) => match decode_result(&line) {
                    Some(result) => return Ok(result),
                    None => eprintln!("{line}"),
                },
                Err(RecvTimeoutError::Disconnected) => return Err(self.ended()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if Instant::now() >= deadline {
                self.kill();
                return Err("it passed its wall time".into());
            }
            if resident_mb(self.pid()).is_some_and(|mb| mb > memory_mb) {
                self.kill();
                return Err(format!("it went over its memory limit of {memory_mb} MB"));
            }
        }
    }

    /// Why the child stopped answering, once it has exited.
    fn ended(&mut self) -> String {
        match self.process.wait() {
            Ok(status) if status.code() == Some(EXIT_MEMORY) => {
                "it went over its memory limit".into()
            }
            Ok(status) if status.code() == Some(crate::net_udp::EXIT_WALL) => {
                "it passed its wall time".into()
            }
            Ok(status) => format!("its process crashed ({status})"),
            Err(err) => format!("its process stopped answering ({err})"),
        }
    }

    pub(crate) fn kill(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }

    /// Why the child stopped, if it has exited (it is then reaped); `None` while it runs.
    pub(crate) fn exited(&mut self) -> Option<String> {
        match self.process.try_wait() {
            Ok(Some(_)) => Some(self.ended()),
            Ok(None) => None,
            Err(err) => Some(format!("its process could not be checked ({err})")),
        }
    }
}

/// The exit code of a session child that went over its memory limit.
pub const EXIT_MEMORY: i32 = 3;

/// Resident memory of process `pid` in MB, where the platform says (Linux).
pub fn resident_mb(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

/// Ended process sessions whose reason the server keeps.
const MAX_ENDED: usize = 64;

/// An open process session.
struct Live {
    child: Child,
    key: PoolKey,
    deadline: Instant,
    /// A networked session (`netsim_open`), for the server-wide count.
    net: bool,
}

/// The server's process sessions and its pool of warm children.
struct ProcessSessions {
    config: ProcessConfig,
    idle: BTreeMap<PoolKey, VecDeque<Child>>,
    live: BTreeMap<String, Live>,
    /// Why each process session that closed without `session_close` ended.
    ended: BTreeMap<String, String>,
    next_id: u32,
    /// Networked sessions over UDP (MCP-23): a child for the server and one per client.
    udp: BTreeMap<String, crate::udp_session::UdpSession>,
}

impl ProcessSessions {
    fn new(config: ProcessConfig) -> Self {
        Self {
            config,
            idle: BTreeMap::new(),
            live: BTreeMap::new(),
            ended: BTreeMap::new(),
            next_id: 1,
            udp: BTreeMap::new(),
        }
    }

    /// Drops every UDP session that has ended with no call on it (its wall time passed, or a
    /// child exited), stopping the rest of its children and keeping why, so it no longer holds
    /// a place under the caps.
    fn purge_udp(&mut self) {
        let ended: Vec<(String, String)> = self
            .udp
            .iter_mut()
            .filter_map(|(id, session)| session.ended().map(|why| (id.clone(), why)))
            .collect();
        for (id, why) in ended {
            self.udp.remove(&id);
            self.remember_ended(&id, format!("session {id} ended: its {why}"));
        }
    }

    fn remember_ended(&mut self, id: &str, message: String) {
        if self.ended.len() >= MAX_ENDED {
            self.ended.pop_first();
        }
        self.ended.insert(id.to_string(), message);
    }

    /// Opens a networked session over UDP (MCP-23), within the caps: one UDP session at a
    /// time (`mcp.netsim_udp_max_sessions`), inside the count of networked sessions.
    fn open_udp(&mut self, args: &Value, store: &SessionStore) -> Result<ToolOutput, ToolError> {
        self.purge_udp();
        if self.udp.len() >= self.config.udp_max_sessions {
            return Err(ToolError::failed(format!(
                "{} networked session(s) over UDP may be open on this server \
                 (mcp.netsim_udp_max_sessions); close one with netsim_close",
                self.config.udp_max_sessions
            )));
        }
        self.net_room(store)?;
        let id = match args["id"].as_str() {
            Some(id)
                if store.is_open(id) || self.live.contains_key(id) || self.udp.contains_key(id) =>
            {
                return Err(ToolError::invalid("/id", format!("session `{id}` is open")));
            }
            Some(id) => id.to_string(),
            None => loop {
                let id = format!("u{}", self.next_id);
                self.next_id += 1;
                if !store.is_open(&id) && !self.udp.contains_key(&id) {
                    break id;
                }
            },
        };
        let (session, out) = crate::udp_session::open(&self.config, &id, args)?;
        self.udp.insert(id, session);
        Ok(out.into())
    }

    /// Runs a call on UDP session `id`. A child that died ends the session and stops the rest.
    fn forward_udp(&mut self, id: &str, tool: &str, args: &Value) -> Result<ToolOutput, ToolError> {
        use crate::udp_session::Failure;
        let session = self
            .udp
            .get_mut(id)
            .expect("the router checked the session");
        let result = match tool {
            "netsim_close" => Ok(None),
            "netsim_open" => Err(Failure::Call(ToolError::invalid(
                "/id",
                format!("session `{id}` is open"),
            ))),
            _ if tool.starts_with("netsim_") => session.netsim_tool(id, tool, args).map(Some),
            _ => session.session_tool(id, tool, args),
        };
        match result {
            Ok(Some(value)) => Ok(value.into()),
            Ok(None) => {
                // Dropping the session kills and reaps every child.
                self.udp.remove(id);
                Ok(json!({ "closed": id }).into())
            }
            Err(Failure::Call(err)) => Err(err),
            Err(Failure::Ended(why)) => {
                self.udp.remove(id);
                let message = format!("session {id} ended: its {why}");
                self.remember_ended(id, message.clone());
                Err(ToolError::failed(format!(
                    "{message}. Every child of the session was stopped; open a new one with \
                     netsim_open."
                )))
            }
        }
    }

    /// Opens a networked session (`netsim_open`) in a child. The child checks the arguments;
    /// this side keeps the count, since each child sees only its own session.
    fn open_net(&mut self, args: &Value, store: &SessionStore) -> Result<ToolOutput, ToolError> {
        self.net_room(store)?;
        self.open_with("netsim_open", args, store)
    }

    /// Whether the server has room for one more networked session: the one count for both
    /// routes, children and this process together (MCP-10 PR review, P1).
    fn net_room(&mut self, store: &SessionStore) -> Result<(), ToolError> {
        self.purge_udp();
        let open_now =
            self.live.values().filter(|live| live.net).count() + self.udp.len() + store.net_count();
        if open_now >= crate::MAX_NET_SESSIONS {
            return Err(ToolError::failed(format!(
                "{} networked sessions are open; close one with netsim_close",
                crate::MAX_NET_SESSIONS
            )));
        }
        Ok(())
    }

    fn open(&mut self, args: &Value, store: &SessionStore) -> Result<ToolOutput, ToolError> {
        self.open_with("session_open", args, store)
    }

    fn open_with(
        &mut self,
        tool: &str,
        args: &Value,
        store: &SessionStore,
    ) -> Result<ToolOutput, ToolError> {
        let net = tool == "netsim_open";
        let plugin = args["plugin"].as_str().map(|path| {
            let path = Path::new(path);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                self.config.root.join(path)
            }
        });
        if let Some(path) = &plugin
            && !path.is_file()
        {
            return Err(ToolError::invalid(
                "/plugin",
                format!("no plugin library at {}", path.display()),
            ));
        }
        // Refused settings take no child from the pool; the child checks them again.
        store.check_settings(args.get("settings"))?;
        let memory_mb = args["memory_mb"].as_u64().unwrap_or(self.config.memory_mb);
        let wall_s = args["wall_s"].as_u64().unwrap_or(self.config.wall_s);
        let key = (plugin, memory_mb);
        let warm = self.idle.get_mut(&key).and_then(VecDeque::pop_front);
        let was_warm = warm.is_some();
        let mut child = match warm {
            Some(child) => child,
            None => Child::spawn(&self.config, &key)?,
        };
        let id = loop {
            let id = format!("p{}", self.next_id);
            self.next_id += 1;
            if !store.is_open(&id) {
                break id;
            }
        };
        let deadline = Instant::now() + Duration::from_secs(wall_s);
        let mut open = json!({ "id": id });
        if let Some(settings) = args.get("settings") {
            open["settings"] = settings.clone();
        }
        if net {
            // The scene's own arguments go to the child as they came; where it runs does not.
            open = args.clone();
            for key in ["memory_mb", "wall_s"] {
                open.as_object_mut().map(|o| o.remove(key));
            }
            open["id"] = id.clone().into();
            open["mode"] = "in_process".into();
        }
        let opened = child
            .call(tool, &open, deadline, memory_mb)
            .map_err(|why| ToolError::failed(format!("the process session did not open: {why}")))?;
        let mut output = match opened {
            Ok(output) => output,
            Err(err) => {
                child.kill();
                return Err(err);
            }
        };
        output.value["process"] = json!({
            "pid": child.pid(),
            "warm": was_warm,
            "memory_mb": memory_mb,
            "wall_s": wall_s,
        });
        self.live.insert(
            id,
            Live {
                child,
                key: key.clone(),
                deadline,
                net,
            },
        );
        self.fill(&key);
        Ok(output)
    }

    /// Starts children until `key`'s pool holds `pool_size`.
    fn fill(&mut self, key: &PoolKey) {
        let pool = self.idle.entry(key.clone()).or_default();
        while pool.len() < self.config.pool_size {
            match Child::spawn(&self.config, key) {
                Ok(child) => pool.push_back(child),
                Err(err) => {
                    eprintln!("eucalyptus-mcp: warm session not started: {err}");
                    break;
                }
            }
        }
    }

    /// Runs a call on process session `id`.
    fn forward(&mut self, id: &str, tool: &str, args: &Value) -> Result<ToolOutput, ToolError> {
        let live = self
            .live
            .get_mut(id)
            .expect("the router checked the session");
        let memory_mb = live.key.1;
        match live.child.call(tool, args, live.deadline, memory_mb) {
            Ok(result) => {
                if matches!(tool, "session_close" | "netsim_close") && result.is_ok() {
                    let live = self.live.remove(id).expect("open");
                    // The warmest child goes to the front; the pool keeps its size.
                    let pool = self.idle.entry(live.key).or_default();
                    pool.push_front(live.child);
                    while pool.len() > self.config.pool_size {
                        if let Some(mut extra) = pool.pop_back() {
                            extra.kill();
                        }
                    }
                }
                result
            }
            Err(why) => {
                self.live.remove(id);
                let message = format!("session {id} ended: {why}");
                if self.ended.len() >= MAX_ENDED {
                    self.ended.pop_first();
                }
                self.ended.insert(id.to_string(), message.clone());
                Err(ToolError::failed(format!(
                    "{message}. Open a new one with session_open."
                )))
            }
        }
    }
}

impl Drop for ProcessSessions {
    fn drop(&mut self) {
        // Each UDP session kills and reaps its children as it drops.
        self.udp.clear();
        for live in self.live.values_mut() {
            live.child.kill();
        }
        for child in self.idle.values_mut().flatten() {
            child.kill();
        }
    }
}

/// The registry's [`CallRouter`]: sends calls on process sessions to their child, and records
/// every call that changes an in-process session in its call log.
pub(crate) struct SessionRouter {
    sessions: Arc<SessionStore>,
    processes: Option<ProcessSessions>,
    /// The in-process session and tick of the call running now, recorded if it succeeds.
    pending: Option<(String, u64)>,
}

impl SessionRouter {
    pub(crate) fn new(sessions: Arc<SessionStore>, processes: Option<ProcessConfig>) -> Self {
        Self {
            sessions,
            processes: processes.map(ProcessSessions::new),
            pending: None,
        }
    }
}

impl CallRouter for SessionRouter {
    fn route(
        &mut self,
        tool: &str,
        args: &Value,
        permission: Permission,
        _ctx: &CallContext,
    ) -> Option<Result<ToolOutput, ToolError>> {
        self.pending = None;
        if let Some(processes) = self.processes.as_mut() {
            if tool == "netsim_open" && args["transport"] == "udp" {
                return Some(processes.open_udp(args, &self.sessions));
            }
            if let Some(id) = args["session"].as_str()
                && processes.udp.contains_key(id)
            {
                return Some(processes.forward_udp(id, tool, args));
            }
            if tool == "session_open" && args["mode"] == "process" {
                return Some(processes.open(args, &self.sessions));
            }
            // A networked session runs in a child unless the caller asks for this process.
            if tool == "netsim_open" && args["mode"] != "in_process" {
                return Some(processes.open_net(args, &self.sessions));
            }
            // One in this process counts against the same cap as the children do.
            if tool == "netsim_open"
                && let Err(full) = processes.net_room(&self.sessions)
            {
                return Some(Err(full));
            }
            if matches!(tool, "session_open" | "netsim_open")
                && args["id"].as_str().is_some_and(|id| id.starts_with('p'))
            {
                return Some(Err(ToolError::invalid(
                    "/id",
                    "ids starting with `p` name process sessions on this server",
                )));
            }
            if let Some(id) = args["session"].as_str() {
                if processes.live.contains_key(id) {
                    return Some(processes.forward(id, tool, args));
                }
                if let Some(why) = processes.ended.get(id) {
                    return Some(Err(ToolError::not_found(
                        format!("session `{id}`"),
                        format!("{why}. Open a new one with session_open."),
                    )));
                }
            }
        }
        let changes = matches!(
            permission,
            Permission::WorldWrite | Permission::SessionManage
        );
        if changes
            && tool != "session_close"
            && let Some(id) = args["session"].as_str()
            && let Some(tick) = self.sessions.tick_of(id)
        {
            self.pending = Some((id.to_string(), tick));
        }
        None
    }

    fn after(
        &mut self,
        tool: &str,
        args: &Value,
        _permission: Permission,
        result: &Result<ToolOutput, ToolError>,
    ) {
        if let Some((id, tick)) = self.pending.take()
            && result.is_ok()
        {
            self.sessions.record(
                &id,
                RecordedCall {
                    tick,
                    tool: tool.to_string(),
                    args: args.clone(),
                },
            );
        }
    }
}

/// Runs a session's call log (`session_call_log`'s result) on a fresh session of `registry`,
/// opened with the `session_open` arguments `open`, and says whether it ends at the same tick
/// with the same state hash.
pub fn replay_calls(registry: &mut Registry, log: &Value, open: &Value) -> Result<Value, String> {
    let ctx = CallContext::new("replay");
    if log["transport"] == "udp" || log["open"]["transport"] == "udp" || open["transport"] == "udp"
    {
        return Err(crate::udp_session::NO_REPLAY.to_string());
    }
    let calls: Vec<RecordedCall> = serde_json::from_value(log["calls"].clone())
        .map_err(|err| format!("a call log has `calls`: {err}"))?;
    // A networked session's log names the tool that opens it.
    let open_tool = log["open_tool"].as_str().unwrap_or("session_open");
    let opened = registry
        .call(open_tool, open, &ctx)
        .map_err(|err| err.to_string())?;
    let session = opened.value["session"].clone();
    for (index, call) in calls.iter().enumerate() {
        let mut args = call.args.clone();
        args["session"] = session.clone();
        // Snapshot ids start with their session's id (`s1.2`).
        if let (Some(snapshot), Some(old), Some(new)) = (
            args["snapshot"].as_str(),
            call.args["session"].as_str(),
            session.as_str(),
        ) && let Some(rest) = snapshot.strip_prefix(old)
        {
            args["snapshot"] = json!(format!("{new}{rest}"));
        }
        registry
            .call(&call.tool, &args, &ctx)
            .map_err(|err| format!("call {index} ({}): {err}", call.tool))?;
    }
    let replayed = registry
        .call("session_call_log", &json!({ "session": session }), &ctx)
        .map_err(|err| err.to_string())?
        .value;
    let ticks = |log: &Value| -> Vec<Value> {
        log["calls"]
            .as_array()
            .map(|calls| calls.iter().map(|call| call["tick"].clone()).collect())
            .unwrap_or_default()
    };
    let _ = registry.call("session_close", &json!({ "session": session }), &ctx);
    Ok(json!({
        "calls": calls.len(),
        "tick": replayed["tick"],
        "hash": replayed["hash"],
        "same_ticks": ticks(&replayed) == ticks(log) && replayed["tick"] == log["tick"],
        // A networked session has a hash for every side (`hashes`); all of them must match.
        "same_hash": replayed["hash"] == log["hash"] && replayed["hashes"] == log["hashes"],
    }))
}

/// Serves one process session's calls: one JSON call a line on stdin, one result a line on
/// stdout, until stdin closes. Every session it opens loads the game `plugin`, and runs its jobs
/// on `workers` deterministic workers. It exits with [`EXIT_MEMORY`] once the process holds more
/// than `memory_mb`, where the platform reports it.
pub fn serve_session_child(
    root: &Path,
    plugin: Option<PathBuf>,
    memory_mb: Option<u64>,
    workers: usize,
) -> Result<(), String> {
    let sessions = crate::Sessions::sandbox();
    sessions.set_plugin(plugin);
    sessions.set_workers(workers);
    let mut registry = crate::headless_registry(root, sessions).map_err(|err| err.to_string())?;
    let ctx = CallContext::new("eucalyptus-session");
    let mut stdout = std::io::stdout();
    let mut first = true;
    let mut lines = std::io::stdin().lock().lines();
    while let Some(line) = lines.next() {
        let line = line.map_err(|err| err.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let call: Value = serde_json::from_str(&line).unwrap_or_default();
        // A UDP session's part (MCP-23) is chosen by the first line alone, never by an argument.
        // Its own thread reads stdin from here on, so this one lets go of it first.
        if std::mem::take(&mut first) && crate::net_udp::is_start(&call) {
            drop(lines);
            return crate::net_udp::serve(&call, memory_mb);
        }
        let tool = call["tool"].as_str().unwrap_or_default();
        let result = registry.call(tool, &call["args"], &ctx);
        writeln!(stdout, "{}", encode_result(&result)).map_err(|err| err.to_string())?;
        stdout.flush().map_err(|err| err.to_string())?;
        if let Some(limit) = memory_mb
            && resident_mb(std::process::id()).is_some_and(|mb| mb > limit)
        {
            eprintln!("eucalyptus-session: over its {limit} MB memory limit");
            std::process::exit(EXIT_MEMORY);
        }
    }
    Ok(())
}

pub(crate) fn encode_result(result: &Result<ToolOutput, ToolError>) -> String {
    match result {
        Ok(output) => {
            let images: Vec<Value> = output
                .images
                .iter()
                .map(|image| json!({ "mime": image.mime, "hex": hex(&image.bytes) }))
                .collect();
            json!({ "ok": output.value, "images": images })
        }
        Err(err) => {
            let mut out = json!({ "code": err.code(), "message": err.to_string() });
            match err {
                ToolError::InvalidInput { pointer, message } => {
                    out["pointer"] = json!(pointer);
                    out["message"] = json!(message);
                }
                ToolError::NotFound { what, hint } => {
                    out["what"] = json!(what);
                    out["hint"] = json!(hint);
                }
                _ => {}
            }
            json!({ "error": out })
        }
    }
    .to_string()
}

/// A child's result line; `None` for a line that is not one.
fn decode_result(line: &str) -> Option<Result<ToolOutput, ToolError>> {
    let value = serde_json::from_str::<Value>(line).ok()?;
    if let Some(err) = value.get("error") {
        let text = |key: &str| err[key].as_str().unwrap_or_default().to_string();
        return Some(Err(match err["code"].as_str() {
            Some("invalid_input") => ToolError::invalid(text("pointer"), text("message")),
            Some("not_found") => ToolError::not_found(text("what"), text("hint")),
            _ => ToolError::failed(text("message")),
        }));
    }
    value.get("ok")?;
    let mut output = ToolOutput::new(value["ok"].clone());
    for image in value["images"].as_array().into_iter().flatten() {
        let mime = match image["mime"].as_str() {
            Some("image/png") => "image/png",
            _ => continue,
        };
        if let Some(bytes) = unhex(image["hex"].as_str().unwrap_or_default()) {
            output = output.with_image(Image { mime, bytes });
        }
    }
    Some(Ok(output))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}
