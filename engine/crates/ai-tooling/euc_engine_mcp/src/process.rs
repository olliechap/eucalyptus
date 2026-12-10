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
//!
//! What a caller can make the server start is bounded. Process sessions count against the same
//! cap as sessions in this process ([`MAX_SESSIONS`](crate::sessions::MAX_SESSIONS) together),
//! which is per registry: `serve --http` makes one registry for each MCP session. Every child,
//! live, warm or one of a UDP session's, also holds a place in one [`ChildBudget`] that every
//! registry made from the same [`ProcessConfig`] shares, so the server as a whole runs at most
//! [`MAX_CHILDREN`] (MCP-30).
//! Warm children are kept for at most [`MAX_POOL_KEYS`] plugin and memory limit pairs: opening
//! with one more pair stops the children of the pair used longest ago. Every tool call first
//! stops the process sessions whose wall time has passed, so an idle session does not keep its
//! child or its place. A plugin library must be inside the project folder.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_agent_surface::{
    CallContext, CallRouter, Image, Permission, Registry, ToolError, ToolOutput,
};
use euc_reflect::settings::Values;
use serde_json::{json, Value};

use crate::sessions::{RecordedCall, SessionStore};

/// The most session children one server runs at once, live, warm and UDP together, across every
/// registry made from one [`ProcessConfig`] (MCP-30): a safety limit, like [`MAX_UDP_SESSIONS`].
/// It fits eight live sessions, one UDP session's server and clients and 23 warm children.
pub const MAX_CHILDREN: usize = 64;

/// Places warm children may not take, kept for live sessions and a UDP session: eight live
/// sessions and one UDP session's server and [`MAX_NET_CLIENTS`](crate::net_session::MAX_NET_CLIENTS)
/// clients.
const WARM_HEADROOM: usize =
    crate::sessions::MAX_SESSIONS + 1 + crate::net_session::MAX_NET_CLIENTS as usize;

/// The server-wide count of session children (MCP-30). Clones share the count. Each child holds
/// a `ChildPermit` that gives its place back when the child is dropped.
#[derive(Clone)]
pub struct ChildBudget {
    used: Arc<AtomicUsize>,
    max: usize,
}

impl ChildBudget {
    /// A budget of `max` children.
    pub fn new(max: usize) -> Self {
        Self {
            used: Arc::default(),
            max,
        }
    }

    /// Children holding a place now.
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    pub fn max(&self) -> usize {
        self.max
    }

    /// Takes `n` places, when the count stays at or under `limit` (never over the budget).
    fn take_within(&self, n: usize, limit: usize) -> Option<ChildPermit> {
        let limit = limit.min(self.max);
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(n).filter(|&after| after <= limit)
            })
            .ok()
            .map(|_| ChildPermit {
                used: Arc::clone(&self.used),
                n,
            })
    }

    /// Takes `n` places, or says the server is full.
    pub(crate) fn take(&self, n: usize) -> Result<ChildPermit, ToolError> {
        self.take_within(n, self.max).ok_or_else(|| {
            ToolError::failed(format!(
                "the server runs {} of its {} session children (live, warm and UDP, across every \
                 session on it), and this needs {n} more; close a session first",
                self.used(),
                self.max
            ))
        })
    }

    /// One place for a warm child, leaving room for live sessions and a UDP session.
    fn take_warm(&self) -> Option<ChildPermit> {
        self.take_within(1, self.max.saturating_sub(WARM_HEADROOM))
    }
}

impl std::fmt::Debug for ChildBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChildBudget({}/{})", self.used(), self.max)
    }
}

/// Two configs are equal when they share one count.
impl PartialEq for ChildBudget {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.used, &other.used) && self.max == other.max
    }
}

/// Places in a [`ChildBudget`], given back on drop.
pub(crate) struct ChildPermit {
    used: Arc<AtomicUsize>,
    n: usize,
}

impl Drop for ChildPermit {
    fn drop(&mut self) {
        self.used.fetch_sub(self.n, Ordering::AcqRel);
    }
}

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
    /// The children every registry made from this config (and its clones) shares (MCP-30).
    pub budget: ChildBudget,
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
            budget: ChildBudget::new(MAX_CHILDREN),
        }
    }

    /// The launcher every child of this server starts from.
    pub(crate) fn launcher(&self) -> euc_verify_scenes::process::Launcher {
        euc_verify_scenes::process::Launcher {
            exe: self.exe.clone(),
            root: self.root.clone(),
            workers: self.workers,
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

/// One `eucalyptus-session` child, started by the shared launcher (MCP-23, PR 2 layering
/// addendum L1, L3), with its answers read as tool results.
/// It holds its place in the server's [`ChildBudget`] until it is dropped.
pub(crate) struct Child(
    euc_verify_scenes::process::Child,
    // Declared after the child, so the child is stopped before its place is given back.
    #[allow(dead_code)] ChildPermit,
);

impl Child {
    /// A child for a live session, when the budget has room.
    pub(crate) fn spawn(config: &ProcessConfig, key: &PoolKey) -> Result<Self, ToolError> {
        let permit = config.budget.take(1)?;
        Self::spawn_with(config, key, permit)
    }

    /// A warm child, when the budget has room beyond what live and UDP sessions are kept.
    fn spawn_warm(config: &ProcessConfig, key: &PoolKey) -> Option<Result<Self, ToolError>> {
        let permit = config.budget.take_warm()?;
        Some(Self::spawn_with(config, key, permit))
    }

    fn spawn_with(
        config: &ProcessConfig,
        key: &PoolKey,
        permit: ChildPermit,
    ) -> Result<Self, ToolError> {
        euc_verify_scenes::process::Child::spawn(&config.launcher(), key.0.as_deref(), key.1)
            .map(|child| Self(child, permit))
            .map_err(ToolError::failed)
    }

    pub(crate) fn pid(&self) -> u32 {
        self.0.pid()
    }

    /// Runs one call in the child, in a replay context when `replay` (MCP-40). `Err` when the
    /// child is gone or had to be stopped; the child is then dead and reaped.
    pub(crate) fn call(
        &mut self,
        tool: &str,
        args: &Value,
        replay: bool,
        deadline: Instant,
        memory_mb: u64,
    ) -> Result<Result<ToolOutput, ToolError>, String> {
        let line = if replay {
            self.0.call_replayed(tool, args, deadline, memory_mb)
        } else {
            self.0.call(tool, args, deadline, memory_mb)
        };
        line.map(|line| decode_result(&line))
    }

    pub(crate) fn kill(&mut self) {
        self.0.kill();
    }
}

/// Resident memory of process `pid` in MB, where the platform says (Linux).
pub use euc_verify_scenes::process::resident_mb;
/// The exit code of a session child that went over its memory limit.
pub use euc_verify_scenes::process::EXIT_MEMORY;

/// Ended process sessions whose reason the server keeps.
const MAX_ENDED: usize = 64;

/// The most game plugin and memory limit pairs the server keeps warm children for. A caller
/// chooses both, so without a limit each new pair would leave `mcp.session_pool_size` children
/// running for good.
pub const MAX_POOL_KEYS: usize = 4;

/// Where process sessions read the time from: the system's, or a test's.
pub(crate) type Clock = fn() -> Instant;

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
    /// The keys of `idle`, the one used longest ago first; at most [`MAX_POOL_KEYS`].
    pool_order: VecDeque<PoolKey>,
    /// The time, for wall-time limits.
    now: Clock,
    live: BTreeMap<String, Live>,
    /// Why each process session that closed without `session_close` ended.
    ended: BTreeMap<String, String>,
    next_id: u32,
    /// Networked sessions over UDP (MCP-23): a child for the server and one per client.
    udp: BTreeMap<String, crate::udp_session::UdpSession>,
}

impl ProcessSessions {
    fn new(config: ProcessConfig, now: Clock) -> Self {
        Self {
            config,
            idle: BTreeMap::new(),
            pool_order: VecDeque::new(),
            now,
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

    /// Stops every process session whose wall time has passed, keeping why. A call on a session
    /// checks its own deadline; this covers the ones nobody calls.
    fn sweep(&mut self) {
        let now = (self.now)();
        let expired: Vec<String> = self
            .live
            .iter()
            .filter(|(_, live)| now >= live.deadline)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            if let Some(mut live) = self.live.remove(&id) {
                live.child.kill();
            }
            self.remember_ended(&id, format!("session {id} ended: it passed its wall time"));
        }
    }

    /// Whether one more session may open: sessions in children and in this process share the
    /// one cap `session_open` describes.
    fn room(&self, store: &SessionStore) -> Result<(), ToolError> {
        let max = crate::sessions::MAX_SESSIONS;
        if self.live.len() + store.plain_count() >= max {
            return Err(ToolError::failed(format!(
                "{max} sessions are open; close one with session_close"
            )));
        }
        Ok(())
    }

    /// `key`'s pool of warm children, marked as the one used last. Pools beyond
    /// [`MAX_POOL_KEYS`] are dropped, the one used longest ago first, and their children stopped.
    fn pool(&mut self, key: &PoolKey) -> &mut VecDeque<Child> {
        self.pool_order.retain(|other| other != key);
        self.pool_order.push_back(key.clone());
        while self.pool_order.len() > MAX_POOL_KEYS {
            let Some(old) = self.pool_order.pop_front() else {
                break;
            };
            for mut child in self.idle.remove(&old).into_iter().flatten() {
                child.kill();
            }
        }
        self.idle.entry(key.clone()).or_default()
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
        let plugin = match args["plugin"].as_str() {
            Some(path) => Some(plugin_in_project(&self.config.root, Path::new(path))?),
            None => None,
        };
        self.room(store)?;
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
        // Opening has no wall budget to lift, so it is never sent as a replayed call.
        let opened = child
            .call(tool, &open, false, deadline, memory_mb)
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
        while self.pool(key).len() < self.config.pool_size {
            match Child::spawn_warm(&self.config, key) {
                Some(Ok(child)) => self.pool(key).push_back(child),
                Some(Err(err)) => {
                    eprintln!("eucalyptus-mcp: warm session not started: {err}");
                    break;
                }
                // The server-wide budget keeps the rest for live sessions.
                None => break,
            }
        }
    }

    /// Runs a call on process session `id`.
    /// A call made in a replay context runs in one in the child too (MCP-40).
    fn forward(
        &mut self,
        id: &str,
        tool: &str,
        args: &Value,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let live = self
            .live
            .get_mut(id)
            .expect("the router checked the session");
        let memory_mb = live.key.1;
        match live
            .child
            .call(tool, args, ctx.is_replay(), live.deadline, memory_mb)
        {
            Ok(result) => {
                if matches!(tool, "session_close" | "netsim_close") && result.is_ok() {
                    let live = self.live.remove(id).expect("open");
                    // The warmest child goes to the front; the pool keeps its size.
                    let pool_size = self.config.pool_size;
                    let pool = self.pool(&live.key);
                    pool.push_front(live.child);
                    while pool.len() > pool_size {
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
                self.remember_ended(id, message.clone());
                Err(ToolError::failed(format!(
                    "{message}. Open a new one with session_open."
                )))
            }
        }
    }
}

/// The plugin library `path` names (relative to the project `root`, or absolute), which must be
/// a file inside the project folder once links and `..` are resolved: a caller may load the
/// project's own game, never any library on the machine.
fn plugin_in_project(root: &Path, path: &Path) -> Result<PathBuf, ToolError> {
    let joined = root.join(path);
    let missing = || {
        ToolError::invalid(
            "/plugin",
            format!("no plugin library at {}", joined.display()),
        )
    };
    let real = joined.canonicalize().map_err(|_| missing())?;
    if !real.is_file() {
        return Err(missing());
    }
    let inside = root.canonicalize().is_ok_and(|root| real.starts_with(root));
    if !inside {
        return Err(ToolError::invalid(
            "/plugin",
            format!(
                "the plugin library {} is outside the project folder {}",
                joined.display(),
                root.display()
            ),
        ));
    }
    Ok(real)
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
    pub(crate) fn new(
        sessions: Arc<SessionStore>,
        processes: Option<ProcessConfig>,
        now: Clock,
    ) -> Self {
        Self {
            sessions,
            processes: processes.map(|config| ProcessSessions::new(config, now)),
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
        ctx: &CallContext,
    ) -> Option<Result<ToolOutput, ToolError>> {
        self.pending = None;
        if let Some(processes) = self.processes.as_mut() {
            processes.sweep();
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
            // One in this process counts against the same cap as the children do.
            if tool == "session_open"
                && let Err(full) = processes.room(&self.sessions)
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
                    return Some(processes.forward(id, tool, args, ctx));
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

/// The tools that may open a replayed session.
const REPLAY_OPEN_TOOLS: [&str; 2] = ["session_open", "netsim_open"];

/// What a registry that replays `log` is granted: opening a session, reading and changing its
/// world and reading the catalogue, plus the network simulation for a networked session's log.
/// A log is a file from anywhere, so replaying one must not be able to change the project.
pub fn replay_grants(log: &Value) -> euc_agent_surface::Grants {
    let mut grants = vec![
        Permission::SessionManage,
        Permission::WorldRead,
        Permission::WorldWrite,
        Permission::CatalogueRead,
    ];
    if log["open_tool"] == "netsim_open" {
        grants.push(Permission::NetSimulate);
    }
    euc_agent_surface::Grants::only(grants)
}

/// The open arguments `eucalyptus-mcp replay` opens `log`'s session with, `plugin` being its
/// `--plugin` library (MCP-40). A plain session opens as a process session that loads `plugin`,
/// or with no arguments in this process. A networked session opens with its own logged
/// arguments (`clients`, `seed`, `link`, ...), which it needs to reach the logged hashes, and
/// with `plugin` runs in a child, as the server that logged it ran it by default; its scene is
/// the engine's network test scene, which loads no game plugin (`netsim_open` takes none).
pub fn replay_open(log: &Value, plugin: Option<&Path>) -> Value {
    if log["open_tool"] == "netsim_open" {
        // The scene's arguments alone: where and under which limits the original ran are
        // this host's to choose, whatever a log from anywhere says (MCP-40 review, C1).
        let mut open = match &log["open"] {
            Value::Object(logged) => {
                let mut scene = logged.clone();
                for key in crate::net_session::HOST_OPEN_ARGS {
                    scene.remove(key);
                }
                Value::Object(scene)
            }
            _ => json!({}),
        };
        if plugin.is_some() {
            open["mode"] = json!("process");
        }
        return open;
    }
    match plugin {
        Some(plugin) => json!({ "mode": "process", "plugin": plugin }),
        None => json!({}),
    }
}

/// Runs a session's call log (`session_call_log`'s result) on a fresh session of `registry`,
/// opened with the `session_open` arguments `open`, and says whether it ends at the same tick
/// with the same state hash.
pub fn replay_calls(registry: &mut Registry, log: &Value, open: &Value) -> Result<Value, String> {
    // A replayed call runs without the wall budget (MCP-37).
    let ctx = CallContext::replay(crate::net_session::REPLAY_CLIENT);
    if log["transport"] == "udp" || log["open"]["transport"] == "udp" || open["transport"] == "udp"
    {
        return Err(crate::udp_session::NO_REPLAY.to_string());
    }
    let calls: Vec<RecordedCall> = serde_json::from_value(log["calls"].clone())
        .map_err(|err| format!("a call log has `calls`: {err}"))?;
    // A networked session's log names the tool that opens it.
    let open_tool = match &log["open_tool"] {
        Value::Null => "session_open",
        Value::String(tool) if REPLAY_OPEN_TOOLS.contains(&tool.as_str()) => tool,
        other => {
            return Err(format!(
                "a call log's `open_tool` is session_open or netsim_open, not {other}"
            ));
        }
    };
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
    let live = CallContext::new("eucalyptus-session");
    let replay = CallContext::replay(crate::net_session::REPLAY_CLIENT);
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
        let result = registry.call(tool, &call["args"], call_context(&call, &live, &replay));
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

/// The context a child runs `call` in (MCP-40): a replay context when its line says the host
/// replays it ([`REPLAY_FIELD`] is `true`), which only [`Child::call`] with `replay` writes and
/// only for a call the host itself makes in a replay context; a live one otherwise. A tool's
/// arguments are under `args`, so no client's input can set the field.
///
/// [`REPLAY_FIELD`]: euc_verify_scenes::process::REPLAY_FIELD
fn call_context<'a>(
    call: &Value,
    live: &'a CallContext,
    replay: &'a CallContext,
) -> &'a CallContext {
    if call[euc_verify_scenes::process::REPLAY_FIELD] == true {
        replay
    } else {
        live
    }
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

/// A child's answer line as a tool result.
pub(crate) fn decode_result(value: &Value) -> Result<ToolOutput, ToolError> {
    if let Some(err) = value.get("error") {
        let text = |key: &str| err[key].as_str().unwrap_or_default().to_string();
        return Err(match err["code"].as_str() {
            Some("invalid_input") => ToolError::invalid(text("pointer"), text("message")),
            Some("not_found") => ToolError::not_found(text("what"), text("hint")),
            _ => ToolError::failed(text("message")),
        });
    }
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
    Ok(output)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// MCP-40: only the line's own `replay` field makes a replay context. A tool's arguments
    /// cannot, nor any value but `true`.
    #[test]
    fn only_a_replay_line_runs_in_a_replay_context() {
        let live = CallContext::new("eucalyptus-session");
        let replay = CallContext::replay(crate::net_session::REPLAY_CLIENT);
        let context = |line: Value| call_context(&line, &live, &replay).is_replay();
        assert!(context(
            json!({ "tool": "session_step", "args": {}, "replay": true })
        ));
        assert!(!context(json!({ "tool": "session_step", "args": {} })));
        assert!(!context(
            json!({ "tool": "session_step", "args": { "replay": true } })
        ));
        assert!(!context(
            json!({ "tool": "session_step", "args": {}, "replay": "true" })
        ));
        assert!(!context(
            json!({ "tool": "session_step", "args": {}, "replay": 1 })
        ));
    }

    /// MCP-40: a networked log replays with its own open arguments, in a child under `--plugin`;
    /// a plain one as before.
    #[test]
    fn a_replay_opens_with_the_logged_arguments() {
        let net = json!({
            "open_tool": "netsim_open",
            "open": { "clients": 2, "seed": 3, "link": { "latency_ms": 30 } },
        });
        assert_eq!(replay_open(&net, None), net["open"]);
        let mut in_child = net["open"].clone();
        in_child["mode"] = json!("process");
        assert_eq!(replay_open(&net, Some(Path::new("game.so"))), in_child);
        // Where and under which limits the original ran never reaches the replay (C1).
        let hosted = json!({
            "open_tool": "netsim_open",
            "open": { "clients": 2, "seed": 3, "wall_s": 86400, "memory_mb": 131072,
                "mode": "in_process", "id": "p9" },
        });
        let scene = json!({ "clients": 2, "seed": 3 });
        assert_eq!(replay_open(&hosted, None), scene);
        let mut scene_in_child = scene.clone();
        scene_in_child["mode"] = json!("process");
        assert_eq!(
            replay_open(&hosted, Some(Path::new("game.so"))),
            scene_in_child
        );
        let plain = json!({ "calls": [] });
        assert_eq!(replay_open(&plain, None), json!({}));
        assert_eq!(
            replay_open(&plain, Some(Path::new("game.so"))),
            json!({ "mode": "process", "plugin": "game.so" })
        );
    }
}
