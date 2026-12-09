//! The studio link: a person's running studio, served to agents through files in the project.
//!
//! The studio opens no port and calls no model; it uses the network only for Git Sync, Push and
//! LFS locks, when a person presses them or an agent asks for a lock (`collab_lock`). So `eucalyptus-mcp` and the studio talk through a
//! mailbox in the project, `.eucalyptus/studio/`, which works the same on every system with
//! nothing but the standard library:
//!
//! | File | Written by | Holds |
//! |---|---|---|
//! | `host.json` | The studio, every second while it serves ([`StudioHost`]) | Who is at it, what is open, how many tools; gone when it stops |
//! | `tools.json` | The studio, when its commands change | The `editor_*` and `collab_*` tools: name, title, summary, permission and input schema |
//! | `calls/<id>.json` | A server, one per call ([`StudioLink::call`]) | Tool, arguments, caller, run, the server's grants and a deadline |
//! | `results/<id>.json` | The studio | The call's result or error |
//! | `clients/<pid>.json` | Each server, every second while a studio serves ([`StudioWatch`]) | Which agent is connected, so the person sees it |
//!
//! Every file is written whole and renamed into place, so a reader never sees half of one. The
//! studio claims a call by renaming it to `<id>.json.taken` before it runs it; a server that
//! gives up waiting removes its call file, and when that works the call never ran. The studio
//! runs calls on its own frame, within `mcp.sync_budget_us`, as staged edits through its
//! command dispatcher; the server waits `mcp.studio_call_timeout_ms` for the answer.
//!
//! Permissions stay with the server: its registry checks the grants and the input schema, and
//! writes the audit log, before a call reaches the mailbox. The studio checks the grants and
//! the schema again. Anyone who can write into `.eucalyptus/` can also edit the project's
//! files, so the mailbox needs no other secret, and none is kept.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use euc_agent_surface::{
    intern, AgentSurface, Args, CallContext, Grants, Image, Permission, ToolDesc, ToolError,
    ToolOutput,
};
use euc_reflect::settings::{SettingValue, Values};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The mailbox, from the project root.
pub const DIR: &str = ".eucalyptus/studio";

/// A studio or server whose heartbeat is older than this has closed or crashed.
pub const STALE_MS: u64 = 5_000;

/// How often the studio and connected servers write their heartbeat.
const BEAT_MS: u64 = 1_000;

/// Mailbox files nobody collected are removed after this long: longer than the longest call
/// timeout (`mcp.studio_call_timeout_ms` is at most 10 minutes).
const RESULT_KEEP_MS: u64 = 15 * 60 * 1000;

/// The tool every server lists, with or without a studio.
pub const STATUS_TOOL: &str = "editor_status";

/// What the studio says about itself in `host.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostInfo {
    /// The studio's process.
    pub pid: u32,
    pub started_ms: u64,
    /// When the studio last wrote this file. Older than [`STALE_MS`] means it is gone.
    pub beat_ms: u64,
    /// The person at the studio, as their tasks and approvals record them.
    pub person: String,
    /// The page the person is on, such as `World`.
    pub page: String,
    /// The level open in World, such as `sample/main`.
    pub level: Option<String>,
    /// The document a call that names none changes: the open level, else the settings.
    pub document: String,
    /// How many items the person has selected.
    pub selected: usize,
    /// Staged groups waiting for the person to accept or reject them.
    pub staged: usize,
    /// Goes up each time `tools.json` changes, so servers know to read it again.
    pub revision: u64,
    pub tools: usize,
}

/// A connected server, from `clients/<pid>.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientInfo {
    pub pid: u32,
    /// The harness, such as `claude-code`, once it has said who it is.
    pub client: String,
    pub started_ms: u64,
    pub beat_ms: u64,
    /// The server was started with `--read-only`, so it lists no editor tools.
    pub read_only: bool,
}

/// One call in `calls/<id>.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CallFile {
    id: String,
    tool: String,
    #[serde(default)]
    args: Value,
    client: String,
    #[serde(default)]
    run: Option<String>,
    /// The permissions the server grants, by name.
    grants: Vec<String>,
    at_ms: u64,
    deadline_ms: u64,
}

/// One answer in `results/<id>.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ResultFile {
    id: String,
    #[serde(default)]
    value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<ErrorFile>,
    #[serde(default)]
    duration_us: u64,
}

/// A [`ToolError`] on disk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ErrorFile {
    code: String,
    message: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pointer: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    hint: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    permission: String,
}

impl ErrorFile {
    fn of(error: &ToolError) -> Self {
        match error {
            ToolError::UnknownTool { name, hint } => Self {
                code: error.code().into(),
                name: name.clone(),
                hint: hint.clone(),
                ..Self::default()
            },
            ToolError::InvalidInput { pointer, message } => Self {
                code: error.code().into(),
                pointer: pointer.clone(),
                message: message.clone(),
                ..Self::default()
            },
            ToolError::PermissionDenied { tool, permission } => Self {
                code: error.code().into(),
                name: tool.clone(),
                permission: permission.as_str().into(),
                ..Self::default()
            },
            ToolError::NotFound { what, hint } => Self {
                code: error.code().into(),
                message: what.clone(),
                hint: hint.clone(),
                ..Self::default()
            },
            ToolError::Failed(message)
            | ToolError::Unauthorized(message)
            | ToolError::OutcomeUnknown(message) => Self {
                code: error.code().into(),
                message: message.clone(),
                ..Self::default()
            },
            ToolError::QuotaExceeded { .. } => Self {
                code: error.code().into(),
                message: error.to_string(),
                ..Self::default()
            },
        }
    }

    fn error(self) -> ToolError {
        match self.code.as_str() {
            "unknown_tool" => ToolError::UnknownTool {
                name: self.name,
                hint: self.hint,
            },
            "invalid_input" => ToolError::invalid(self.pointer, self.message),
            "permission_denied" => match Permission::parse(&self.permission) {
                Some(permission) => ToolError::PermissionDenied {
                    tool: self.name,
                    permission,
                },
                None => ToolError::failed(format!("`{}` was refused", self.name)),
            },
            "not_found" => ToolError::not_found(self.message, self.hint),
            "unauthorized" => ToolError::Unauthorized(self.message),
            "outcome_unknown" => ToolError::OutcomeUnknown(self.message),
            _ => ToolError::Failed(self.message),
        }
    }
}

/// A tool in `tools.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ToolFile {
    name: String,
    title: String,
    summary: String,
    permission: String,
    input: Value,
}

impl ToolFile {
    fn of(tool: &ToolDesc) -> Self {
        Self {
            name: tool.name.into(),
            title: tool.title.into(),
            summary: tool.summary.into(),
            permission: tool.permission.as_str().into(),
            input: tool.input.clone(),
        }
    }

    /// The tool, when its permission is one this build knows.
    fn desc(&self) -> Option<ToolDesc> {
        let permission = Permission::parse(&self.permission)?;
        Some(
            ToolDesc::new(
                intern(&self.name),
                intern(&self.title),
                intern(&self.summary),
                permission,
            )
            .input(self.input.clone()),
        )
    }
}

/// `tools.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct CatalogueFile {
    revision: u64,
    tools: Vec<ToolFile>,
}

/// The link's settings from the project's saved values (`config/engine-mcp.ron`). Unset keys
/// keep the spec's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkSettings {
    /// `mcp.studio_call_timeout_ms`: how long a server waits for the studio to answer a call.
    pub call_timeout_ms: u64,
    /// `mcp.sync_budget_us`: the studio's time per frame for agents' calls; calls left over
    /// wait for the next frame. At least one call runs each frame.
    pub sync_budget_us: u64,
    /// `mcp.sync_call_warn_us`: a single call slower than this is logged and marked slow.
    pub sync_call_warn_us: u64,
    /// `mcp.sync_claimed_timeout_ms`: how long a caller waits for a sync-lane call a frame has
    /// started before it is told "claimed, outcome unknown" (MCP-33).
    pub sync_claimed_timeout_ms: u64,
}

impl Default for LinkSettings {
    fn default() -> Self {
        Self {
            call_timeout_ms: 30_000,
            sync_budget_us: 1_000,
            sync_call_warn_us: 2_000,
            sync_claimed_timeout_ms: 300_000,
        }
    }
}

impl LinkSettings {
    /// The project's saved values for engine-mcp, relative to the project root.
    pub const CONFIG_PATH: &'static str = "config/engine-mcp.ron";

    pub fn from_values(values: &Values) -> Self {
        let int = |key: &str| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as u64)
        };
        let mut out = Self::default();
        if let Some(ms) = int("mcp.studio_call_timeout_ms") {
            out.call_timeout_ms = ms.clamp(1_000, 600_000);
        }
        if let Some(us) = int("mcp.sync_budget_us") {
            out.sync_budget_us = us.clamp(100, 100_000);
        }
        if let Some(us) = int("mcp.sync_call_warn_us") {
            out.sync_call_warn_us = us.clamp(100, 1_000_000);
        }
        if let Some(ms) = int("mcp.sync_claimed_timeout_ms") {
            out.sync_claimed_timeout_ms = ms.clamp(1_000, 3_600_000);
        }
        out
    }

    /// Reads `config/engine-mcp.ron` under the project root; the defaults when it is missing
    /// or does not read.
    pub fn load(root: &Path) -> Self {
        fs::read_to_string(root.join(Self::CONFIG_PATH))
            .ok()
            .and_then(|text| Values::from_ron(&text).ok())
            .map(|values| Self::from_values(&values))
            .unwrap_or_default()
    }

    pub fn call_timeout(&self) -> Duration {
        Duration::from_millis(self.call_timeout_ms)
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// Writes `bytes` beside `path` and renames it into place, so readers see all of it or none.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    write_atomic(path, &bytes)
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// A call id: time, process and a counter, so names sort in the order calls were made.
fn next_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{:013}-{}-{seq:06}", unix_ms(), std::process::id())
}

/// True for a call id this module makes: digits and dashes only, so it is a safe file name.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 64 && id.chars().all(|c| c.is_ascii_digit() || c == '-')
}

fn not_serving() -> ToolError {
    ToolError::failed(
        "No studio is serving this project. Ask the person to open the studio on this project and turn on Agents > Let agents drive this studio, then call editor_status.",
    )
}

/// The mailbox of one project, as both sides see it.
#[derive(Clone, Debug)]
pub struct StudioLink {
    dir: PathBuf,
}

impl StudioLink {
    pub fn for_project(root: &Path) -> Self {
        Self {
            dir: root.join(DIR),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn host_path(&self) -> PathBuf {
        self.dir.join("host.json")
    }

    fn tools_path(&self) -> PathBuf {
        self.dir.join("tools.json")
    }

    fn calls(&self) -> PathBuf {
        self.dir.join("calls")
    }

    fn results(&self) -> PathBuf {
        self.dir.join("results")
    }

    fn clients_dir(&self) -> PathBuf {
        self.dir.join("clients")
    }

    /// What `host.json` says, fresh or not.
    pub fn host(&self) -> Option<HostInfo> {
        read_json(&self.host_path())
    }

    /// The studio serving this project now, if one is: its heartbeat is fresh.
    pub fn live_host(&self) -> Option<HostInfo> {
        self.host()
            .filter(|host| unix_ms().saturating_sub(host.beat_ms) < STALE_MS)
    }

    /// The studio's tools and their revision, as `tools.json` holds them.
    pub fn catalogue(&self) -> Option<(u64, Vec<ToolDesc>)> {
        let file: CatalogueFile = read_json(&self.tools_path())?;
        let tools = file.tools.iter().filter_map(ToolFile::desc).collect();
        Some((file.revision, tools))
    }

    /// Servers with a fresh heartbeat, newest first.
    pub fn clients(&self) -> Vec<ClientInfo> {
        let now = unix_ms();
        let Ok(entries) = fs::read_dir(self.clients_dir()) else {
            return Vec::new();
        };
        let mut found: Vec<ClientInfo> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| read_json::<ClientInfo>(&path))
            .filter(|client| now.saturating_sub(client.beat_ms) < STALE_MS)
            .collect();
        found.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then(a.pid.cmp(&b.pid)));
        found
    }

    /// Sends one call to the studio and waits up to `timeout` for its answer. The registry
    /// has already checked the call against the server's `grants`.
    pub fn call(
        &self,
        tool: &str,
        args: &Value,
        ctx: &CallContext,
        grants: &Grants,
        timeout: Duration,
    ) -> Result<ToolOutput, ToolError> {
        if self.live_host().is_none() {
            return Err(not_serving());
        }
        let now = unix_ms();
        let id = next_id();
        let call = CallFile {
            id: id.clone(),
            tool: tool.into(),
            args: args.clone(),
            client: ctx.client.clone(),
            run: ctx.run.clone(),
            grants: grants.iter().map(|p| p.as_str().to_string()).collect(),
            at_ms: now,
            deadline_ms: now + timeout.as_millis() as u64,
        };
        let path = self.calls().join(format!("{id}.json"));
        write_json(&path, &call)
            .map_err(|err| ToolError::failed(format!("could not reach the studio: {err}")))?;
        let answer = self.results().join(format!("{id}.json"));
        let started = Instant::now();
        let mut wait = Duration::from_millis(2);
        let mut checked = Instant::now();
        loop {
            if let Some(result) = read_json::<ResultFile>(&answer) {
                let _ = fs::remove_file(&answer);
                return match result.error {
                    Some(error) => Err(error.error()),
                    None => Ok(ToolOutput::new(result.value)),
                };
            }
            let gone =
                checked.elapsed() >= Duration::from_millis(BEAT_MS) && self.live_host().is_none();
            if gone || started.elapsed() >= timeout {
                // The call never ran when its file is still there to take back.
                let withdrawn = fs::remove_file(&path).is_ok();
                if read_json::<ResultFile>(&answer).is_some() {
                    continue;
                }
                let what = if gone {
                    "The studio stopped serving before it answered".to_string()
                } else {
                    format!(
                        "The studio did not answer within {} ms",
                        timeout.as_millis()
                    )
                };
                return Err(ToolError::failed(if withdrawn {
                    format!("{what}; the call did not run. Call editor_status, then try again.")
                } else {
                    format!("{what}. The call may still have run: check editor_history before you try again.")
                }));
            }
            if checked.elapsed() >= Duration::from_millis(BEAT_MS) {
                checked = Instant::now();
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_millis(25));
        }
    }
}

/// A call the studio picked up, for its frame to run.
#[derive(Clone, Debug, PartialEq)]
pub struct StudioCall {
    pub id: String,
    pub tool: String,
    pub args: Value,
    /// The harness, such as `claude-code`.
    pub client: String,
    /// The run its changes belong to, when the server named one.
    pub run: Option<String>,
    /// What the server grants. A tool outside them is refused.
    pub grants: Grants,
    pub at_ms: u64,
}

impl StudioCall {
    /// The call's context. A caller that names itself `studio` is still an agent, so its
    /// edits are staged like any agent's.
    pub fn context(&self) -> CallContext {
        let client = self.client.trim();
        let client = if client.is_empty() || client.eq_ignore_ascii_case("studio") {
            "agent"
        } else {
            client
        };
        let ctx = CallContext::new(client);
        match &self.run {
            Some(run) => ctx.with_run(run.clone()),
            None => ctx,
        }
    }
}

enum HostMsg {
    Reply(Box<ResultFile>),
    Publish(CatalogueFile),
    Stop,
}

#[derive(Default)]
struct Shared {
    info: HostInfo,
    clients: Vec<ClientInfo>,
    /// The last time the mailbox could not be written, for the person to see.
    error: Option<String>,
}

/// The studio's side of the link. While it lives, a thread keeps `host.json` fresh, picks up
/// calls, and writes the answers the frame hands back, so the frame never waits on a file.
/// Dropping it stops serving: `host.json` and `tools.json` go, and calls nobody ran are
/// answered with an error.
pub struct StudioHost {
    to_thread: Sender<HostMsg>,
    calls: Receiver<StudioCall>,
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

impl StudioHost {
    /// Starts serving `tools` from the project at `root`. `wake` is called from the link's
    /// thread when calls arrive, so the studio draws a frame to run them. Refuses when another
    /// studio serves the project.
    pub fn start(
        root: &Path,
        mut info: HostInfo,
        tools: &[ToolDesc],
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let link = StudioLink::for_project(root);
        let pid = std::process::id();
        if let Some(other) = link.live_host().filter(|host| host.pid != pid) {
            return Err(format!(
                "Another studio (process {}) is serving this project to agents.",
                other.pid
            ));
        }
        for dir in [link.calls(), link.results(), link.clients_dir()] {
            fs::create_dir_all(&dir)
                .map_err(|err| format!("{} could not be made: {err}", dir.display()))?;
        }
        let now = unix_ms();
        let revision = link.host().map_or(0, |host| host.revision)
            + link.catalogue().map_or(0, |(revision, _)| revision)
            + 1;
        info.pid = pid;
        info.started_ms = now;
        info.beat_ms = now;
        info.revision = revision;
        info.tools = tools.len();
        let catalogue = CatalogueFile {
            revision,
            tools: tools.iter().map(ToolFile::of).collect(),
        };
        write_json(&link.tools_path(), &catalogue)
            .and_then(|()| write_json(&link.host_path(), &info))
            .map_err(|err| format!("the studio link could not be written: {err}"))?;
        let shared = Arc::new(Mutex::new(Shared {
            info,
            ..Shared::default()
        }));
        let (to_thread, from_main) = channel();
        let (to_main, calls) = channel();
        let thread = {
            let shared = Arc::clone(&shared);
            euc_platform::spawn_guarded(
                std::thread::Builder::new().name("studio-link".into()),
                move || serve(link, shared, from_main, to_main, Box::new(wake)),
            )
            .map_err(|err| format!("the studio link did not start: {err}"))?
        };
        Ok(Self {
            to_thread,
            calls,
            shared,
            thread: Some(thread),
        })
    }

    /// The next call waiting, oldest first.
    pub fn next_call(&self) -> Option<StudioCall> {
        self.calls.try_recv().ok()
    }

    /// Hands a call's answer to the link's thread, which writes it.
    pub fn reply(
        &self,
        call: &StudioCall,
        result: &Result<ToolOutput, ToolError>,
        duration: Duration,
    ) {
        let (value, error) = match result {
            Ok(output) => (output.value.clone(), None),
            Err(error) => (Value::Null, Some(ErrorFile::of(error))),
        };
        let _ = self.to_thread.send(HostMsg::Reply(Box::new(ResultFile {
            id: call.id.clone(),
            value,
            error,
            duration_us: duration.as_micros() as u64,
        })));
    }

    /// Publishes a new tool list, after commands were added or removed.
    pub fn publish(&self, tools: &[ToolDesc]) {
        let _ = self.to_thread.send(HostMsg::Publish(CatalogueFile {
            revision: 0,
            tools: tools.iter().map(ToolFile::of).collect(),
        }));
    }

    /// Changes what `host.json` says; the next heartbeat writes it.
    pub fn update(&self, change: impl FnOnce(&mut HostInfo)) {
        if let Ok(mut shared) = self.shared.lock() {
            change(&mut shared.info);
        }
    }

    pub fn info(&self) -> HostInfo {
        self.shared
            .lock()
            .map(|shared| shared.info.clone())
            .unwrap_or_default()
    }

    /// The servers connected now, newest first.
    pub fn clients(&self) -> Vec<ClientInfo> {
        self.shared
            .lock()
            .map(|shared| shared.clients.clone())
            .unwrap_or_default()
    }

    /// Why the mailbox could not be written lately, if it could not.
    pub fn error(&self) -> Option<String> {
        self.shared
            .lock()
            .ok()
            .and_then(|shared| shared.error.clone())
    }
}

impl Drop for StudioHost {
    fn drop(&mut self) {
        let _ = self.to_thread.send(HostMsg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The link's thread: answers, new calls and the heartbeat, until the studio stops serving.
fn serve(
    link: StudioLink,
    shared: Arc<Mutex<Shared>>,
    from_main: Receiver<HostMsg>,
    to_main: Sender<StudioCall>,
    wake: Box<dyn Fn() + Send>,
) {
    // Calls handed to the frame and not answered yet.
    let mut pending: BTreeSet<String> = BTreeSet::new();
    let mut last_beat = Instant::now();
    let mut last_prune: Option<Instant> = None;
    let note = |result: io::Result<()>| {
        if let Err(err) = result
            && let Ok(mut shared) = shared.lock()
        {
            shared.error = Some(err.to_string());
        }
    };
    loop {
        let mut messages = Vec::new();
        match from_main.recv_timeout(Duration::from_millis(20)) {
            Ok(message) => messages.push(message),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => messages.push(HostMsg::Stop),
        }
        loop {
            match from_main.try_recv() {
                Ok(message) => messages.push(message),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    messages.push(HostMsg::Stop);
                    break;
                }
            }
        }
        for message in messages {
            match message {
                HostMsg::Reply(result) => {
                    pending.remove(&result.id);
                    note(answer(&link, &result));
                }
                HostMsg::Publish(mut catalogue) => {
                    let mut info = shared
                        .lock()
                        .map(|shared| shared.info.clone())
                        .unwrap_or_default();
                    info.revision += 1;
                    info.tools = catalogue.tools.len();
                    catalogue.revision = info.revision;
                    note(write_json(&link.tools_path(), &catalogue));
                    if let Ok(mut shared) = shared.lock() {
                        shared.info.revision = info.revision;
                        shared.info.tools = info.tools;
                    }
                    // Write the heartbeat now, so servers see the new revision at once.
                    last_beat = Instant::now() - Duration::from_millis(BEAT_MS);
                }
                HostMsg::Stop => {
                    stop(&link, &pending, &shared);
                    return;
                }
            }
        }
        let mut woke = false;
        for call in claim_calls(&link) {
            match call {
                Ok(call) => {
                    pending.insert(call.id.clone());
                    if to_main.send(call).is_err() {
                        stop(&link, &pending, &shared);
                        return;
                    }
                    woke = true;
                }
                Err(result) => note(answer(&link, &result)),
            }
        }
        if woke {
            wake();
        }
        if last_beat.elapsed() >= Duration::from_millis(BEAT_MS) {
            last_beat = Instant::now();
            let info = shared.lock().map(|mut shared| {
                shared.info.beat_ms = unix_ms();
                shared.info.clone()
            });
            if let Ok(info) = info {
                note(write_json(&link.host_path(), &info));
            }
            let clients = link.clients();
            if let Ok(mut shared) = shared.lock() {
                shared.clients = clients;
            }
            if last_prune.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
                last_prune = Some(Instant::now());
                prune(&link);
            }
        }
    }
}

/// Takes every new call file, oldest first. A call that does not read, or whose deadline
/// passed before the studio saw it, comes back as its error answer.
fn claim_calls(link: &StudioLink) -> Vec<Result<StudioCall, ResultFile>> {
    let Ok(entries) = fs::read_dir(link.calls()) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let id = name.trim_end_matches(".json").to_string();
        if !plain_id(&id) {
            continue;
        }
        let path = link.calls().join(&name);
        let taken = link.calls().join(format!("{name}.taken"));
        // A server that gave up removed its file first; then there is nothing to take.
        if fs::rename(&path, &taken).is_err() {
            continue;
        }
        let failed = |message: String| ResultFile {
            id: id.clone(),
            value: Value::Null,
            error: Some(ErrorFile::of(&ToolError::failed(message))),
            duration_us: 0,
        };
        let call: CallFile = match read_json(&taken) {
            Some(call) => call,
            None => {
                out.push(Err(failed("the studio could not read the call".into())));
                continue;
            }
        };
        if call.id != id {
            out.push(Err(failed("the call's id does not match its file".into())));
            continue;
        }
        if call.deadline_ms < unix_ms() {
            out.push(Err(failed(
                "the call waited past its deadline before the studio saw it, so it did not run"
                    .into(),
            )));
            continue;
        }
        let grants = Grants::only(call.grants.iter().filter_map(|p| Permission::parse(p)));
        out.push(Ok(StudioCall {
            id,
            tool: call.tool,
            args: call.args,
            client: call.client,
            run: call.run,
            grants,
            at_ms: call.at_ms,
        }));
    }
    out
}

/// Writes an answer and drops the claimed call.
fn answer(link: &StudioLink, result: &ResultFile) -> io::Result<()> {
    if !plain_id(&result.id) {
        return Ok(());
    }
    write_json(&link.results().join(format!("{}.json", result.id)), result)?;
    match fs::remove_file(link.calls().join(format!("{}.json.taken", result.id))) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Stops serving: calls handed out and not answered are answered with an error, and the
/// heartbeat and tool list go, so servers stop listing the studio's tools.
fn stop(link: &StudioLink, pending: &BTreeSet<String>, shared: &Arc<Mutex<Shared>>) {
    for id in pending {
        let _ = answer(
            link,
            &ResultFile {
                id: id.clone(),
                value: Value::Null,
                error: Some(ErrorFile::of(&ToolError::failed(
                    "the studio stopped serving before it ran this call, so it did not run",
                ))),
                duration_us: 0,
            },
        );
    }
    let pid = shared.lock().map(|shared| shared.info.pid).unwrap_or(0);
    // Another studio may have taken over since; leave its files alone.
    if link.host().is_none_or(|host| host.pid == pid) {
        let _ = fs::remove_file(link.host_path());
        let _ = fs::remove_file(link.tools_path());
    }
}

/// Drops answers nobody collected, heartbeats of servers long gone, and calls left by a
/// studio or server that stopped mid-call. A call that old is past any deadline.
fn prune(link: &StudioLink) {
    let old = |path: &Path, keep_ms: u64| {
        fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age.as_millis() as u64 > keep_ms)
    };
    for (dir, keep_ms) in [
        (link.results(), RESULT_KEEP_MS),
        (link.clients_dir(), RESULT_KEEP_MS),
        (link.calls(), RESULT_KEEP_MS),
    ] {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if old(&path, keep_ms) {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

/// The server's side: the `editor` namespace, or the `collab` one. `editor_status` is always
/// there; the studio's own tools in the namespace are listed while a studio serves the project,
/// and each call goes through the mailbox to it.
pub struct StudioSurface {
    namespace: &'static str,
    link: StudioLink,
    grants: Grants,
    settings: LinkSettings,
    /// The catalogue revision listed, while a studio serves.
    revision: Option<u64>,
    tools: Vec<ToolDesc>,
}

impl StudioSurface {
    /// The link for the project at `root`. `grants` are the server's: the studio checks every
    /// call against them again.
    pub fn new(root: &Path, grants: Grants) -> Self {
        Self::for_namespace("editor", root, grants)
    }

    /// The studio's `collab_*` tools: version-control status, locks, changelists and checks,
    /// which the studio answers through `euc_collab`. Listed while a studio serves.
    pub fn collab(root: &Path, grants: Grants) -> Self {
        Self::for_namespace("collab", root, grants)
    }

    fn for_namespace(namespace: &'static str, root: &Path, grants: Grants) -> Self {
        Self {
            namespace,
            link: StudioLink::for_project(root),
            grants,
            settings: LinkSettings::load(root),
            revision: None,
            tools: Vec::new(),
        }
    }

    fn status_tool() -> ToolDesc {
        ToolDesc::new(
            STATUS_TOOL,
            "Is a studio open",
            "Whether a person's Eucalyptus studio is open on this project and lets agents drive it, what they have open (page, level, selection, staged changes) and how many editor tools it serves. Call it before the other editor_* tools, which appear only while a studio serves.",
            Permission::CatalogueRead,
        )
    }

    fn status(&self) -> Value {
        let read_only = !self.grants.allows(Permission::EditorDrive);
        match self.link.live_host() {
            Some(host) => {
                let mut next = if self.tools.is_empty() {
                    "The studio's tools are not listed yet; list the tools again.".to_string()
                } else {
                    "Use editor_cmd_world_editor_find to read the open level, and editor_invoke with a `run` named after your task to change it. Your changes are staged for the person to accept or reject.".to_string()
                };
                if read_only {
                    next = "This server is read-only, so it lists no editor tools: every one needs editor.drive.".into();
                } else if host.level.is_none() {
                    next.push_str(" No level is open: ask the person to open one in World before you place anything.");
                }
                json!({
                    "studio": "serving",
                    "person": host.person,
                    "page": host.page,
                    "level": host.level,
                    "document": host.document,
                    "selected": host.selected,
                    "staged_groups": host.staged,
                    "tools": host.tools,
                    "since_ms": host.started_ms,
                    "read_only": read_only,
                    "next": next,
                })
            }
            None => json!({
                "studio": "not_serving",
                "read_only": read_only,
                "next": "No studio is serving this project. Ask the person to open the studio on this project and turn on Agents > Let agents drive this studio. Its editor_* tools appear here while it serves.",
            }),
        }
    }
}

impl AgentSurface for StudioSurface {
    fn namespace(&self) -> &'static str {
        self.namespace
    }

    fn summary(&self) -> &'static str {
        if self.namespace == "collab" {
            "Version control in the person's open studio: status, locks, changelists and pre-submit checks, while it lets agents drive it. editor_status says whether one does. No tool commits or pushes: a person does that from the studio."
        } else {
            "The person's open studio: its commands, edit history, selection and staged review, while it lets agents drive it. editor_status says whether one does."
        }
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let mut tools = Vec::new();
        if self.namespace == "editor" {
            tools.push(Self::status_tool());
        }
        tools.extend(self.tools.iter().cloned());
        tools
    }

    fn refresh(&mut self) -> bool {
        let want = self.link.live_host().map(|host| host.revision);
        if want == self.revision {
            return false;
        }
        match want {
            None => {
                self.revision = None;
                let changed = !self.tools.is_empty();
                self.tools.clear();
                changed
            }
            Some(revision) => match self.link.catalogue() {
                Some((found, tools)) if found == revision => {
                    self.revision = Some(revision);
                    let prefix = format!("{}_", self.namespace);
                    self.tools = tools
                        .into_iter()
                        .filter(|tool| tool.name.starts_with(&prefix) && tool.name != STATUS_TOOL)
                        .collect();
                    true
                }
                // The list is being written; look again on the next refresh.
                _ => false,
            },
        }
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        if tool == STATUS_TOOL {
            return Ok(self.status().into());
        }
        if !self.tools.iter().any(|known| known.name == tool) {
            return Err(ToolError::UnknownTool {
                name: tool.into(),
                hint: "Call editor_status: the studio's tools are listed only while it serves."
                    .into(),
            });
        }
        // Every change one connection makes forms one staged group unless the call names its
        // own run (editor_invoke's `run`).
        let ctx = match &ctx.run {
            Some(_) => ctx.clone(),
            None => ctx
                .clone()
                .with_run(format!("{}-{}", ctx.client, std::process::id())),
        };
        let output = self.link.call(
            tool,
            args.0,
            &ctx,
            &self.grants,
            self.settings.call_timeout(),
        )?;
        Ok(with_capture(output))
    }
}

/// A capture's PNG goes to the client as an image, not as base64 text in the result.
fn with_capture(mut output: ToolOutput) -> ToolOutput {
    let png = output
        .value
        .pointer_mut("/result")
        .and_then(Value::as_object_mut)
        .and_then(|result| {
            let text = result.get("png_base64")?.as_str()?;
            let bytes = decode_base64(text)?;
            result.remove("png_base64");
            result.insert("png".into(), json!("sent as an image"));
            Some(bytes)
        });
    match png {
        Some(bytes) => output.with_image(Image::png(bytes)),
        None => output,
    }
}

/// Standard base64, padded or not. `None` when it is not base64.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut bits = 0u32;
    let mut count = 0u32;
    for byte in text.trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

/// A server's watch on the studio, for its stdio loop to call about once a second. While a
/// studio serves the project it keeps `clients/<pid>.json` fresh, so the person sees the
/// agent connected. [`StudioWatch::tick`] says when the studio's tools changed, so the server
/// can tell its client to list them again. Dropping it removes the client file.
pub struct StudioWatch {
    link: StudioLink,
    me: ClientInfo,
    revision: Option<u64>,
    beating: bool,
}

impl StudioWatch {
    pub fn new(root: &Path, read_only: bool) -> Self {
        let link = StudioLink::for_project(root);
        let revision = link.live_host().map(|host| host.revision);
        Self {
            link,
            me: ClientInfo {
                pid: std::process::id(),
                started_ms: unix_ms(),
                read_only,
                ..ClientInfo::default()
            },
            revision,
            beating: false,
        }
    }

    fn file(&self) -> PathBuf {
        self.link
            .clients_dir()
            .join(format!("{}.json", self.me.pid))
    }

    /// Writes the heartbeat for `client` while a studio serves. True when the studio's tool
    /// list changed since the last tick: it opened, closed, or published new tools.
    pub fn tick(&mut self, client: &str) -> bool {
        let host = self.link.live_host();
        if host.is_some() {
            self.me.client = client.to_string();
            self.me.beat_ms = unix_ms();
            self.beating = write_json(&self.file(), &self.me).is_ok();
        } else if self.beating {
            let _ = fs::remove_file(self.file());
            self.beating = false;
        }
        let revision = host.map(|host| host.revision);
        let changed = revision != self.revision;
        self.revision = revision;
        changed
    }
}

impl Drop for StudioWatch {
    fn drop(&mut self) {
        if self.beating {
            let _ = fs::remove_file(self.file());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::Registry;

    fn project(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc_studio_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn echo_tools() -> Vec<ToolDesc> {
        vec![ToolDesc::new(
            "editor_cmd_echo",
            "Echo",
            "Says it back.",
            Permission::EditorDrive,
        )
        .input(json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"], "additionalProperties": false}))]
    }

    /// A stand-in studio frame: runs calls on its own thread until told to stop.
    fn frames(
        host: StudioHost,
    ) -> (
        Arc<std::sync::atomic::AtomicBool>,
        JoinHandle<Vec<StudioCall>>,
    ) {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while !flag.load(Ordering::SeqCst) {
                while let Some(call) = host.next_call() {
                    let result = match call.tool.as_str() {
                        "editor_cmd_echo" => Ok(ToolOutput::new(json!({
                            "text": call.args["text"],
                            "by": call.context().client,
                            "run": call.context().run,
                        }))),
                        _ => Err(ToolError::invalid("/text", "too quiet")),
                    };
                    host.reply(&call, &result, Duration::from_micros(5));
                    seen.push(call);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            drop(host);
            seen
        });
        (stop, thread)
    }

    #[test]
    fn a_served_studio_answers_calls_and_its_tools_come_and_go() {
        let root = project("serve");
        let mut registry = Registry::new(Grants::all());
        registry
            .register(StudioSurface::new(&root, Grants::all()))
            .unwrap();
        let ctx = CallContext::new("claude-code");
        let status = registry.call(STATUS_TOOL, &json!({}), &ctx).unwrap();
        assert_eq!(status.value["studio"], "not_serving");
        assert!(!registry.refresh());
        assert!(registry.tool("editor_cmd_echo").is_none());

        let mut watch = StudioWatch::new(&root, false);
        let host = StudioHost::start(
            &root,
            HostInfo {
                person: "Ollie".into(),
                level: Some("sample/main".into()),
                ..HostInfo::default()
            },
            &echo_tools(),
            || {},
        )
        .unwrap();
        assert!(watch.tick("claude-code"), "the studio's tools appeared");
        assert!(!watch.tick("claude-code"));
        let (stop, thread) = frames(host);
        assert!(registry.refresh());
        let status = registry.call(STATUS_TOOL, &json!({}), &ctx).unwrap();
        assert_eq!(status.value["studio"], "serving");
        assert_eq!(status.value["person"], "Ollie");
        let out = registry
            .call("editor_cmd_echo", &json!({"text": "hi"}), &ctx)
            .unwrap();
        assert_eq!(out.value["text"], "hi");
        assert_eq!(out.value["by"], "claude-code");
        let run = format!("claude-code-{}", std::process::id());
        assert_eq!(out.value["run"], run.as_str(), "one run per connection");
        // The registry checks the schema before the mailbox; the studio's own errors come back.
        assert!(matches!(
            registry.call("editor_cmd_echo", &json!({}), &ctx),
            Err(ToolError::InvalidInput { .. })
        ));
        let clients = StudioLink::for_project(&root).clients();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].client, "claude-code");

        stop.store(true, Ordering::SeqCst);
        let seen = thread.join().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].grants.allows(Permission::EditorDrive));
        assert!(StudioLink::for_project(&root).live_host().is_none());
        assert!(registry.refresh(), "the tools go with the studio");
        assert!(registry.tool("editor_cmd_echo").is_none());
        assert!(watch.tick("claude-code"));
        let late = StudioLink::for_project(&root).call(
            "editor_cmd_echo",
            &json!({"text": "x"}),
            &ctx,
            &Grants::all(),
            Duration::from_millis(200),
        );
        assert!(matches!(late, Err(ToolError::Failed(ref m)) if m.contains("No studio")));
        drop(watch);
        assert!(StudioLink::for_project(&root).clients().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn collab_tools_list_in_their_own_namespace() {
        let root = project("collab");
        // A server that may read assets but not drive the studio still gets collab_status.
        let grants = Grants::only([Permission::CatalogueRead, Permission::AssetRead]);
        let mut registry = Registry::new(grants.clone());
        registry
            .register(StudioSurface::new(&root, grants.clone()))
            .unwrap();
        registry
            .register(StudioSurface::collab(&root, grants))
            .unwrap();
        let mut tools = echo_tools();
        tools.push(
            ToolDesc::new(
                "collab_status",
                "Read version-control status",
                "Changed files and locks.",
                Permission::AssetRead,
            )
            .input(json!({"type": "object", "properties": {}, "additionalProperties": false})),
        );
        let host = StudioHost::start(&root, HostInfo::default(), &tools, || {}).unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    while let Some(call) = host.next_call() {
                        let result = Ok(ToolOutput::new(json!({"tool": call.tool})));
                        host.reply(&call, &result, Duration::from_micros(5));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        };
        assert!(registry.refresh());
        let collab: Vec<_> = registry
            .namespaces()
            .into_iter()
            .filter(|ns| ns.name == "collab")
            .collect();
        assert_eq!(collab.len(), 1);
        assert!(registry.tool("collab_status").is_some());
        assert!(registry.tool("editor_cmd_echo").is_some());
        let ctx = CallContext::new("claude-code");
        let out = registry.call("collab_status", &json!({}), &ctx).unwrap();
        assert_eq!(out.value["tool"], "collab_status");
        assert!(
            matches!(
                registry.call("editor_cmd_echo", &json!({"text": "hi"}), &ctx),
                Err(ToolError::PermissionDenied { .. })
            ),
            "editor tools still need editor.drive"
        );
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap();
        assert!(registry.refresh());
        assert!(registry.tool("collab_status").is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_studio_that_does_not_answer_times_out_cleanly() {
        let root = project("timeout");
        let host = StudioHost::start(&root, HostInfo::default(), &echo_tools(), || {}).unwrap();
        let link = StudioLink::for_project(&root);
        // The frame never runs; the thread hands the call over but nobody answers.
        let slow = link.call(
            "editor_cmd_echo",
            &json!({"text": "x"}),
            &CallContext::new("codex"),
            &Grants::all(),
            Duration::from_millis(300),
        );
        assert!(
            matches!(slow, Err(ToolError::Failed(ref m)) if m.contains("did not answer")),
            "{slow:?}"
        );
        let call = host.next_call().expect("the studio picked the call up");
        assert_eq!(call.client, "codex");
        drop(host);
        assert!(link.live_host().is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_second_studio_is_refused_and_errors_round_trip() {
        let root = project("second");
        let link = StudioLink::for_project(&root);
        write_json(
            &link.host_path(),
            &HostInfo {
                pid: std::process::id() + 1,
                beat_ms: unix_ms(),
                ..HostInfo::default()
            },
        )
        .unwrap();
        let refused = StudioHost::start(&root, HostInfo::default(), &[], || {});
        assert!(matches!(refused, Err(ref m) if m.contains("Another studio")));
        for error in [
            ToolError::invalid("/a", "bad"),
            ToolError::not_found("level", "open one"),
            ToolError::PermissionDenied {
                tool: "editor_cmd_x".into(),
                permission: Permission::EditorDrive,
            },
            ToolError::UnknownTool {
                name: "editor_x".into(),
                hint: "list".into(),
            },
            ToolError::failed("broke"),
        ] {
            assert_eq!(ErrorFile::of(&error).error(), error);
        }
        let call = StudioCall {
            id: "1".into(),
            tool: "editor_invoke".into(),
            args: Value::Null,
            client: "Studio".into(),
            run: None,
            grants: Grants::all(),
            at_ms: 0,
        };
        assert_eq!(
            call.context().client,
            "agent",
            "an agent cannot be the person"
        );
        assert!(plain_id(&next_id()));
        assert!(!plain_id("../x"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn captures_arrive_as_images() {
        assert_eq!(decode_base64("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(decode_base64("Zm8=").unwrap(), b"fo");
        assert_eq!(decode_base64("Zg==").unwrap(), b"f");
        assert!(decode_base64("no!").is_none());
        let out = with_capture(ToolOutput::new(
            json!({"tx_id": null, "result": {"png_base64": "AQID", "size": [2, 2]}}),
        ));
        assert_eq!(out.images.len(), 1);
        assert_eq!(out.images[0].bytes, vec![1, 2, 3]);
        assert_eq!(out.value["result"]["png"], "sent as an image");
        assert!(out.value["result"].get("png_base64").is_none());
    }

    #[test]
    fn settings_come_from_the_project() {
        let values = Values::from_ron(
            r#"{"mcp.studio_call_timeout_ms": 5000, "mcp.sync_budget_us": 4000, "mcp.sync_call_warn_us": 9, "mcp.sync_claimed_timeout_ms": 20000}"#,
        )
        .unwrap();
        let settings = LinkSettings::from_values(&values);
        assert_eq!(settings.call_timeout(), Duration::from_secs(5));
        assert_eq!(settings.sync_budget_us, 4000);
        assert_eq!(settings.sync_claimed_timeout_ms, 20_000);
        assert_eq!(
            settings.sync_call_warn_us, 100,
            "clamped to the declared range"
        );
        assert_eq!(
            LinkSettings::load(Path::new("/nowhere")),
            LinkSettings::default()
        );
    }
}
