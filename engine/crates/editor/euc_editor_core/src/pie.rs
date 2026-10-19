//! Play in the editor (PIE): the studio plays the project's game and comes back to the editor.
//!
//! The studio is one program for every game, and a game is its own crate with its own binary,
//! so Play runs the game as a child process (EDSHELL-D12): [`process::CargoLauncher`] builds the
//! game's binary with cargo, starts it with the `--pie` flags of [`euc_kernel::pie`], and talks
//! to it over the child's stdin and stdout. Nothing opens a port. The game says hello with what
//! it honours (pause, step, a camera start), sends its tick and state, and exits on `stop`. The
//! editor's own documents are never handed to the game, so Stop leaves the level as it was.
//!
//! [`Pie`] holds the one session a studio runs at a time and turns the run's events into a
//! [`PieState`]: building, starting, running, paused, stopping, then stopped or failed, each
//! with a sentence a person can act on. The `pie.*` commands ([`commands`]) drive it, so the
//! Play button, the palette, shortcuts and agents share one path.

pub mod commands;
pub mod process;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The protocol between the studio and a game: flags, hello, status and commands.
pub use euc_kernel::pie as protocol;
/// A camera start, in the level's metres and degrees: what [`PieContext::camera`] holds.
pub use euc_kernel::pie::{CameraStart, PieCommand};
use euc_kernel::pie::{PieArgs, PieStart, PREFIX, PROTOCOL};
use serde::Serialize;
use serde_json::{json, Value as Json};

pub use commands::register;

/// What a Play run is: one window, servers with clients, or simulation with no player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PieMode {
    /// The game in its own window, played by the person.
    #[default]
    Standalone,
    /// A listen server and clients (phase 3).
    ListenServer,
    /// A dedicated server and clients (phase 3).
    DedicatedServer,
    /// The game with no window and no player; the game decides what runs (Sky Pool Drop lets
    /// its bot play).
    SimulateOnly,
}

impl PieMode {
    /// The value `editor.pie.default_mode` stores.
    pub fn as_str(self) -> &'static str {
        match self {
            PieMode::Standalone => "standalone",
            PieMode::ListenServer => "listen_server",
            PieMode::DedicatedServer => "dedicated_server",
            PieMode::SimulateOnly => "simulate_only",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            PieMode::Standalone,
            PieMode::ListenServer,
            PieMode::DedicatedServer,
            PieMode::SimulateOnly,
        ]
        .into_iter()
        .find(|mode| mode.as_str() == text)
    }

    pub fn label(self) -> &'static str {
        match self {
            PieMode::Standalone => "Standalone",
            PieMode::ListenServer => "Listen server and clients",
            PieMode::DedicatedServer => "Dedicated server and clients",
            PieMode::SimulateOnly => "Simulate",
        }
    }

    /// The game's run mode, or why this mode cannot run yet.
    fn run_mode(self) -> Result<euc_kernel::pie::PieMode, String> {
        match self {
            PieMode::Standalone => Ok(euc_kernel::pie::PieMode::Standalone),
            PieMode::SimulateOnly => Ok(euc_kernel::pie::PieMode::Simulate),
            PieMode::ListenServer | PieMode::DedicatedServer => Err(format!(
                "{} arrives in phase 3, with replication and transport.",
                self.label()
            )),
        }
    }
}

/// Where the player starts (`editor.pie.start_at`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PieStartAt {
    /// The game's own start.
    #[default]
    PlayerStart,
    /// The editor camera, where the game supports it.
    Camera,
}

impl PieStartAt {
    pub fn as_str(self) -> &'static str {
        match self {
            PieStartAt::PlayerStart => "player_start",
            PieStartAt::Camera => "camera",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "player_start" => Some(PieStartAt::PlayerStart),
            "camera" => Some(PieStartAt::Camera),
            _ => None,
        }
    }
}

/// The game Play runs.
#[derive(Clone, Debug, PartialEq)]
pub struct PieTarget {
    /// The game's folder name under `engine/games/`, such as `sky-pool-drop`.
    pub slug: String,
    /// What people call it: `Sky Pool Drop`.
    pub name: String,
    /// The cargo package: `sky_pool_drop`.
    pub crate_name: String,
    /// The game's folder; the game runs from here.
    pub dir: PathBuf,
    /// What else the game needs to run: arguments, environment, the ways it plays.
    pub launch: PieLaunch,
}

/// What a game needs beyond Play's flags, from its `game.ron` and the person's own values
/// (a data pack outside the repository, say). The host fills it in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PieLaunch {
    /// Arguments after Play's flags and the run's own.
    pub args: Vec<String>,
    /// Environment variables the game starts with.
    pub env: Vec<(String, String)>,
    /// The ways to play the game takes; empty takes every way.
    pub modes: Vec<PieMode>,
    /// Why a way to play is left out.
    pub modes_note: String,
    /// Why Play cannot start the game as it is set up, such as a data pack that is not set.
    pub problem: Option<String>,
}

impl PieLaunch {
    /// True when the game takes `mode`.
    pub fn takes(&self, mode: PieMode) -> bool {
        self.modes.is_empty() || self.modes.contains(&mode)
    }
}

impl PieTarget {
    /// A game under `<project>/engine/games/<slug>`, named from its slug until it says hello.
    pub fn from_slug(project: &std::path::Path, slug: &str) -> Self {
        let name = slug
            .split('-')
            .filter(|word| !word.is_empty())
            .map(|word| {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            slug: slug.to_string(),
            name,
            crate_name: slug.replace('-', "_"),
            dir: project.join("engine/games").join(slug),
            launch: PieLaunch::default(),
        }
    }

    /// True when `level` (relative to the project root, with `/`) is in this game's folder.
    pub fn owns_level(&self, level: &str) -> bool {
        let level = level.replace('\\', "/");
        level
            .strip_prefix("engine/games/")
            .and_then(|rest| rest.strip_prefix(self.slug.as_str()))
            .is_some_and(|rest| rest.starts_with('/'))
    }
}

/// What the editor has open when Play starts. The host keeps it current.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PieContext {
    /// The level open in World, relative to the project root. Play passes it to the game only
    /// when it is in the game's folder.
    pub level: Option<String>,
    /// The World camera, in the level's metres. Used only with the game's own level.
    pub camera: Option<CameraStart>,
}

/// The person's Play settings, which the host reads from `editor.pie.*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PieDefaults {
    pub mode: PieMode,
    pub start_at: PieStartAt,
}

/// One Play run, as asked for. Unset fields come from [`PieDefaults`] and [`PieContext`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PieDesc {
    pub mode: Option<PieMode>,
    pub start_at: Option<PieStartAt>,
    /// Start with the simulation paused, for stepping from the first tick.
    pub paused: bool,
    /// Play this level instead of the open one, relative to the project root.
    pub level: Option<String>,
    /// More arguments for the game, after the Play flags, such as `--round 3`.
    pub args: Vec<String>,
}

/// How bad a run's line is, for the output log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineLevel {
    Info,
    Warn,
    Error,
}

/// Something a run did. A [`PieRun`] reports these as they happen.
#[derive(Clone, Debug, PartialEq)]
pub enum RunEvent {
    /// A line of the build's output.
    BuildLine { line: String, level: LineLevel },
    /// The build finished; this program runs next.
    Built { exe: PathBuf },
    /// The build failed: the first error, in a sentence.
    BuildFailed { error: String },
    /// The game's process started.
    Started { command: String },
    /// A line the game wrote.
    Line { line: String, stderr: bool },
    /// The game's process ended, with its exit code when it has one.
    Exited { code: Option<i32> },
    /// The game could not be started.
    Failed { error: String },
}

/// A running build and game, as the launcher started it.
pub trait PieRun: Send {
    /// The events since the last call, in order, without waiting.
    fn poll(&mut self) -> Vec<RunEvent>;
    /// Writes a command to the game's stdin.
    fn send(&mut self, command: PieCommand) -> Result<(), String>;
    /// Ends the build or the game now.
    fn kill(&mut self);
}

/// Builds and starts a game.
pub trait PieLauncher: Send {
    /// Starts building and running `target` with `args` in the background.
    fn launch(&mut self, target: &PieTarget, args: Vec<String>) -> Result<Box<dyn PieRun>, String>;
}

/// Where a session is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PieState {
    /// Cargo is building the game.
    Building,
    /// The game started and has not said hello yet.
    Starting,
    Running,
    Paused,
    /// Asked to stop; waiting for it to exit.
    Stopping,
    /// Ended: stopped, or the game closed.
    Stopped,
    /// Did not build, did not start, or ended with an error.
    Failed,
}

impl PieState {
    pub fn as_str(self) -> &'static str {
        match self {
            PieState::Building => "building",
            PieState::Starting => "starting",
            PieState::Running => "running",
            PieState::Paused => "paused",
            PieState::Stopping => "stopping",
            PieState::Stopped => "stopped",
            PieState::Failed => "failed",
        }
    }

    /// Still building or running: Play cannot start again until it ends.
    pub fn is_live(self) -> bool {
        !matches!(self, PieState::Stopped | PieState::Failed)
    }
}

/// What the game said in its hello.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GameHello {
    pub game: String,
    pub window: bool,
    pub pause: bool,
    pub step: bool,
    pub start: String,
    pub level: Option<String>,
    pub tick_hz: Option<u32>,
    pub note: String,
}

/// Something the host shows the person: a toast, and a line in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PieNotice {
    pub text: String,
    pub failed: bool,
}

impl PieNotice {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: false,
        }
    }

    fn failure(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: true,
        }
    }
}

/// A session as agents and the Play controls read it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PieStatus {
    pub session_id: u64,
    /// The game's folder name.
    pub game: String,
    /// What people call it.
    pub game_name: String,
    pub mode: PieMode,
    pub state: PieState,
    /// The game's fixed tick, when it reports one.
    pub tick: Option<u64>,
    pub paused: bool,
    /// Ticks asked for by step that the game has not reported yet.
    pub stepping: u32,
    /// The game opened a window.
    pub window: bool,
    pub can_pause: bool,
    pub can_step: bool,
    /// Where the player started: `player_start` or `camera`.
    pub start: Option<String>,
    /// The level the game opened, or `None` when it played its own default.
    pub level: Option<String>,
    /// A sentence from the game or the studio about this run.
    pub note: String,
    /// The game's own facts, such as its round and where the player is.
    pub detail: Json,
    /// Why it failed.
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    /// The newest lines of its output.
    pub log: Vec<String>,
}

/// How many output lines a session keeps for its status and its error.
const TAIL: usize = 40;

/// One Play run.
pub struct PieSession {
    pub id: u64,
    pub target: PieTarget,
    pub mode: PieMode,
    state: PieState,
    run: Box<dyn PieRun>,
    hello: Option<GameHello>,
    tick: Option<u64>,
    paused: bool,
    /// The tick a step asked for, until the game reports it.
    step_to: Option<u64>,
    /// Ticks asked for by step before the game reported any tick.
    steps_asked: u32,
    detail: Json,
    note: String,
    error: Option<String>,
    exit_code: Option<i32>,
    /// The first errors of a failed build.
    build_errors: Vec<String>,
    tail: VecDeque<String>,
    started: Instant,
    /// When it entered its state: the handshake times out from here.
    since: Instant,
    stop_by: Option<Instant>,
    /// Asked to start paused.
    start_paused: bool,
}

impl PieSession {
    fn new(
        id: u64,
        target: PieTarget,
        mode: PieMode,
        run: Box<dyn PieRun>,
        note: String,
        start_paused: bool,
        now: Instant,
    ) -> Self {
        Self {
            id,
            target,
            mode,
            state: PieState::Building,
            run,
            hello: None,
            tick: None,
            paused: false,
            step_to: None,
            steps_asked: 0,
            detail: Json::Null,
            note,
            error: None,
            exit_code: None,
            build_errors: Vec::new(),
            tail: VecDeque::new(),
            started: now,
            since: now,
            stop_by: None,
            start_paused,
        }
    }

    pub fn state(&self) -> PieState {
        self.state
    }

    pub fn hello(&self) -> Option<&GameHello> {
        self.hello.as_ref()
    }

    /// The game honours pause and resume.
    pub fn can_pause(&self) -> bool {
        self.hello.as_ref().is_some_and(|hello| hello.pause)
    }

    pub fn can_step(&self) -> bool {
        self.hello.as_ref().is_some_and(|hello| hello.step)
    }

    fn name(&self) -> &str {
        &self.target.name
    }

    fn set_state(&mut self, state: PieState, now: Instant) {
        if self.state != state {
            self.state = state;
            self.since = now;
        }
    }

    fn keep(&mut self, line: &str) {
        if self.tail.len() == TAIL {
            self.tail.pop_front();
        }
        self.tail.push_back(line.to_string());
    }

    /// The newest lines, for an error message: the last few that are not blank.
    fn tail_text(&self, lines: usize) -> String {
        let kept: Vec<&str> = self
            .tail
            .iter()
            .rev()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .take(lines)
            .collect();
        kept.into_iter().rev().collect::<Vec<_>>().join(" / ")
    }

    fn fail(&mut self, error: String, now: Instant) -> PieNotice {
        self.error = Some(error.clone());
        self.set_state(PieState::Failed, now);
        PieNotice::failure(error)
    }

    fn on_event(&mut self, event: RunEvent, now: Instant) -> Option<PieNotice> {
        match event {
            RunEvent::BuildLine { line, level } => {
                log_line("pie.build", &self.target.slug, &line, level);
                if level == LineLevel::Error && self.build_errors.len() < 3 {
                    self.build_errors.push(line.trim().to_string());
                }
                self.keep(&line);
                None
            }
            RunEvent::Built { exe } => {
                tracing::info!(target: "pie", game = %self.target.slug, exe = %exe.display(), "Built {}", self.target.name);
                None
            }
            RunEvent::BuildFailed { error } => {
                let mut text = format!("{} did not build. {error}", self.target.name);
                if self.build_errors.iter().any(|e| e.contains("--offline"))
                    || error.contains("--offline")
                {
                    text.push_str(" Some crates are not downloaded yet: run `cargo fetch` in engine/ once. Play builds offline, because the studio uses the network only when you press Sync, Push or a lock.");
                }
                Some(self.fail(text, now))
            }
            RunEvent::Failed { error } => {
                let text = format!("{} did not start. {error}", self.target.name);
                Some(self.fail(text, now))
            }
            RunEvent::Started { command } => {
                tracing::info!(target: "pie", game = %self.target.slug, "Started {command}");
                if self.state == PieState::Building {
                    self.set_state(PieState::Starting, now);
                }
                None
            }
            RunEvent::Line { line, stderr } => {
                if let Some(message) = line.strip_prefix(PREFIX) {
                    return self.on_message(message, now);
                }
                let level = if stderr {
                    stderr_level(&line)
                } else {
                    LineLevel::Info
                };
                log_line("pie", &self.target.slug, &line, level);
                self.keep(&line);
                None
            }
            RunEvent::Exited { code } => self.on_exit(code, now),
        }
    }

    fn on_message(&mut self, message: &str, now: Instant) -> Option<PieNotice> {
        let json: Json = match serde_json::from_str(message) {
            Ok(json) => json,
            Err(error) => {
                tracing::warn!(target: "pie", game = %self.target.slug, %error, "A Play message did not read: {message}");
                return None;
            }
        };
        match json["pie"].as_str() {
            Some("hello") => self.on_hello(&json, now),
            Some("status") => {
                self.tick = json["tick"].as_u64().or(self.tick);
                self.paused = json["paused"].as_bool().unwrap_or(self.paused);
                if let Some(detail) = json.get("detail").filter(|d| d.is_object()) {
                    self.detail = detail.clone();
                }
                if self
                    .step_to
                    .is_some_and(|to| self.tick.is_some_and(|t| t >= to))
                {
                    self.step_to = None;
                }
                if self.tick.is_some() {
                    self.steps_asked = 0;
                }
                if matches!(self.state, PieState::Running | PieState::Paused) {
                    let state = if self.paused {
                        PieState::Paused
                    } else {
                        PieState::Running
                    };
                    self.set_state(state, now);
                }
                None
            }
            Some("bye") => {
                let reason = json["reason"].as_str().unwrap_or("").to_string();
                tracing::info!(target: "pie", game = %self.target.slug, "{} said bye: {reason}", self.target.name);
                None
            }
            other => {
                tracing::warn!(target: "pie", game = %self.target.slug, "An unknown Play message: {other:?}");
                None
            }
        }
    }

    fn on_hello(&mut self, json: &Json, now: Instant) -> Option<PieNotice> {
        let protocol = json["protocol"].as_u64().unwrap_or(0);
        if protocol != u64::from(PROTOCOL) {
            self.run.kill();
            return Some(self.fail(
                format!(
                    "{} speaks Play protocol {protocol}; this studio speaks {PROTOCOL}. Build the studio and the game from the same engine.",
                    self.target.name
                ),
                now,
            ));
        }
        let text = |key: &str| json[key].as_str().unwrap_or("").to_string();
        let hello = GameHello {
            game: text("game"),
            window: json["window"].as_bool().unwrap_or(false),
            pause: json["pause"].as_bool().unwrap_or(false),
            step: json["step"].as_bool().unwrap_or(false),
            start: text("start"),
            level: json["level"].as_str().map(str::to_string),
            tick_hz: json["tick_hz"].as_u64().map(|hz| hz as u32),
            note: text("note"),
        };
        if !hello.game.is_empty() {
            self.target.name = hello.game.clone();
        }
        if !hello.note.is_empty() {
            self.note = if self.note.is_empty() {
                hello.note.clone()
            } else {
                format!("{} {}", hello.note, self.note)
            };
        }
        let paused = self.start_paused && hello.pause;
        self.paused = paused;
        self.hello = Some(hello);
        if self.state == PieState::Stopping {
            return None;
        }
        self.set_state(
            if paused {
                PieState::Paused
            } else {
                PieState::Running
            },
            now,
        );
        let how = match self.mode {
            PieMode::SimulateOnly => "Simulating",
            _ => "Playing",
        };
        Some(PieNotice::info(format!("{how} {}", self.target.name)))
    }

    fn on_exit(&mut self, code: Option<i32>, now: Instant) -> Option<PieNotice> {
        self.exit_code = code;
        let name = self.name().to_string();
        let code_text = code.map_or("no exit code".to_string(), |c| format!("exit code {c}"));
        match self.state {
            PieState::Stopping => {
                self.set_state(PieState::Stopped, now);
                tracing::info!(target: "pie", game = %self.target.slug, "Stopped {name} ({code_text})");
                Some(PieNotice::info(format!("Stopped {name}")))
            }
            PieState::Running | PieState::Paused if code == Some(0) => {
                self.set_state(PieState::Stopped, now);
                Some(PieNotice::info(format!("{name} closed")))
            }
            PieState::Running | PieState::Paused => {
                let tail = self.tail_text(3);
                Some(
                    self.fail(
                        format!("{name} stopped with an error ({code_text}). {tail}")
                            .trim()
                            .to_string(),
                        now,
                    ),
                )
            }
            PieState::Starting | PieState::Building => {
                let tail = self.tail_text(3);
                Some(self.fail(
                    format!(
                        "{name} ended before it answered Play ({code_text}). Its program may not take the --pie flags yet. {tail}"
                    )
                    .trim()
                    .to_string(),
                    now,
                ))
            }
            PieState::Stopped | PieState::Failed => None,
        }
    }

    /// Checks the handshake and stop deadlines.
    fn check_time(&mut self, now: Instant, hello_timeout: Duration) -> Option<PieNotice> {
        if self.state == PieState::Starting && now.duration_since(self.since) >= hello_timeout {
            self.run.kill();
            let secs = hello_timeout.as_secs();
            return Some(self.fail(
                format!(
                    "{} did not answer Play within {secs} s, so the studio ended it. Its program may not take the --pie flags yet.",
                    self.target.name
                ),
                now,
            ));
        }
        if self.state == PieState::Stopping && self.stop_by.is_some_and(|by| now >= by) {
            self.run.kill();
            self.set_state(PieState::Stopped, now);
            return Some(PieNotice::info(format!(
                "{} did not stop in time, so the studio ended it",
                self.target.name
            )));
        }
        None
    }

    fn require_running(&self, what: &str) -> Result<(), String> {
        match self.state {
            PieState::Running | PieState::Paused => Ok(()),
            PieState::Building | PieState::Starting => Err(format!(
                "{} has not started yet; {what} once it is running.",
                self.target.name
            )),
            _ => Err(format!("Play is not running; {what} needs a running game.")),
        }
    }

    /// Asks the game to pause or resume. The state follows when the game reports it, so
    /// `paused` and the tick are always the game's own.
    fn pause(&mut self, paused: bool) -> Result<(), String> {
        self.require_running(if paused { "pause" } else { "resume" })?;
        if !self.can_pause() {
            return Err(cannot(self.name(), "pause"));
        }
        let command = if paused {
            PieCommand::Pause
        } else {
            PieCommand::Resume
        };
        self.run.send(command)?;
        if !paused {
            self.step_to = None;
            self.steps_asked = 0;
        }
        Ok(())
    }

    /// Asks the game to pause and run exactly `ticks` ticks.
    fn step(&mut self, ticks: u32) -> Result<(), String> {
        self.require_running("step")?;
        if !self.can_step() {
            return Err(cannot(self.name(), "step"));
        }
        self.run.send(PieCommand::Step(ticks))?;
        match self.tick {
            Some(tick) => {
                let from = self.step_to.unwrap_or(tick).max(tick);
                self.step_to = Some(from + u64::from(ticks));
            }
            None => self.steps_asked = self.steps_asked.saturating_add(ticks),
        }
        Ok(())
    }

    fn stop(&mut self, now: Instant, timeout: Duration) -> PieNotice {
        match self.state {
            PieState::Building => {
                self.run.kill();
                self.set_state(PieState::Stopped, now);
                PieNotice::info(format!("Stopped building {}", self.target.name))
            }
            PieState::Stopping => {
                // Asked twice: end it now.
                self.run.kill();
                self.set_state(PieState::Stopped, now);
                PieNotice::info(format!("Ended {}", self.target.name))
            }
            _ => {
                if self.run.send(PieCommand::Stop).is_err() {
                    self.run.kill();
                }
                self.stop_by = Some(now + timeout);
                self.set_state(PieState::Stopping, now);
                PieNotice::info(format!("Stopping {}", self.target.name))
            }
        }
    }

    pub fn status(&self, now: Instant) -> PieStatus {
        let stepping = match (self.step_to, self.tick) {
            (Some(to), Some(tick)) => to.saturating_sub(tick) as u32,
            _ => self.steps_asked,
        };
        PieStatus {
            session_id: self.id,
            game: self.target.slug.clone(),
            game_name: self.target.name.clone(),
            mode: self.mode,
            state: self.state,
            tick: self.tick,
            paused: self.paused,
            stepping,
            window: self.hello.as_ref().is_some_and(|h| h.window),
            can_pause: self.can_pause(),
            can_step: self.can_step(),
            start: self.hello.as_ref().map(|h| h.start.clone()),
            level: self.hello.as_ref().and_then(|h| h.level.clone()),
            note: self.note.clone(),
            detail: self.detail.clone(),
            error: self.error.clone(),
            exit_code: self.exit_code,
            elapsed_ms: now.duration_since(self.started).as_millis() as u64,
            log: self.tail.iter().rev().take(12).rev().cloned().collect(),
        }
    }
}

impl Drop for PieSession {
    fn drop(&mut self) {
        if self.state.is_live() {
            self.run.kill();
        }
    }
}

/// Why `target` cannot be played as `mode`: the game's own words when it gives them.
fn not_taken(target: &PieTarget, mode: PieMode) -> String {
    let note = target.launch.modes_note.trim();
    if note.is_empty() {
        format!("{} does not play as {}.", target.name, mode.label())
    } else {
        format!("{} does not play as {}: {note}", target.name, mode.label())
    }
}

fn cannot(game: &str, what: &str) -> String {
    format!(
        "{game} does not take {what} from the studio in this mode. Simulate runs it with pause and step."
    )
}

/// A game's stderr line: an error when it panics or says error, a warning when it warns.
fn stderr_level(line: &str) -> LineLevel {
    let lower = line.to_ascii_lowercase();
    if lower.contains("panicked") || lower.contains("error") {
        LineLevel::Error
    } else if lower.contains("warn") {
        LineLevel::Warn
    } else {
        LineLevel::Info
    }
}

/// Sends a run's line to the output log.
fn log_line(target: &'static str, game: &str, line: &str, level: LineLevel) {
    // `tracing` needs its target at compile time.
    match (target, level) {
        ("pie.build", LineLevel::Error) => tracing::error!(target: "pie.build", game, "{line}"),
        ("pie.build", LineLevel::Warn) => tracing::warn!(target: "pie.build", game, "{line}"),
        ("pie.build", LineLevel::Info) => tracing::info!(target: "pie.build", game, "{line}"),
        (_, LineLevel::Error) => tracing::error!(target: "pie", game, "{line}"),
        (_, LineLevel::Warn) => tracing::warn!(target: "pie", game, "{line}"),
        (_, LineLevel::Info) => tracing::info!(target: "pie", game, "{line}"),
    }
}

/// Play: the game it runs, how it builds and starts it, and the session.
pub struct Pie {
    target: Option<PieTarget>,
    launcher: Option<Box<dyn PieLauncher>>,
    pub context: PieContext,
    pub defaults: PieDefaults,
    session: Option<PieSession>,
    next_id: u64,
    /// What happened that the host has not shown yet.
    notices: Vec<PieNotice>,
    /// How long a started game has to say hello.
    pub hello_timeout: Duration,
    /// How long a game has to exit after `stop` before the studio ends it.
    pub stop_timeout: Duration,
}

impl Default for Pie {
    fn default() -> Self {
        Self::new()
    }
}

impl Pie {
    pub fn new() -> Self {
        Self {
            target: None,
            launcher: None,
            context: PieContext::default(),
            defaults: PieDefaults::default(),
            session: None,
            next_id: 1,
            notices: Vec::new(),
            hello_timeout: Duration::from_secs(30),
            stop_timeout: Duration::from_secs(5),
        }
    }

    /// The game Play runs; `None` when the project has none.
    pub fn set_target(&mut self, target: Option<PieTarget>) {
        self.target = target;
    }

    pub fn target(&self) -> Option<&PieTarget> {
        self.target.as_ref()
    }

    /// How games are built and started.
    pub fn set_launcher(&mut self, launcher: Box<dyn PieLauncher>) {
        self.launcher = Some(launcher);
    }

    pub fn has_launcher(&self) -> bool {
        self.launcher.is_some()
    }

    /// The current or last session.
    pub fn session(&self) -> Option<&PieSession> {
        self.session.as_ref()
    }

    /// True while a session builds or runs.
    pub fn is_live(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.state.is_live())
    }

    /// Why Play cannot start now, or `None` when it can.
    pub fn start_blocked(&self) -> Option<String> {
        if let Some(session) = self.session.as_ref().filter(|s| s.state.is_live()) {
            return Some(format!(
                "Play is already running {}. Stop it first.",
                session.target.name
            ));
        }
        let Some(target) = &self.target else {
            return Some("This project has no game to play. Add one with New game.".into());
        };
        if let Some(problem) = &target.launch.problem {
            return Some(format!(
                "{problem} Set it in Play's launch options, then press Play."
            ));
        }
        if self.launcher.is_none() {
            return Some("This editor has no way to build and run games.".into());
        }
        None
    }

    /// Why `what` (`pause`, `resume` or `step`) cannot be asked of the game now, or `None`
    /// when it can. The commands and the Play controls give the same reason.
    pub fn control_blocked(&self, what: &str) -> Option<String> {
        let Some(session) = self.session.as_ref().filter(|s| s.state.is_live()) else {
            return Some(format!("Play is not running. Press Play, then {what}."));
        };
        match session.state {
            PieState::Running | PieState::Paused => {}
            PieState::Stopping => return Some(format!("{} is stopping.", session.target.name)),
            _ => {
                return Some(format!(
                    "{} has not started yet; {what} once it runs.",
                    session.target.name
                ))
            }
        }
        let (honours, control) = if what == "step" {
            (session.can_step(), "step")
        } else {
            (session.can_pause(), "pause")
        };
        (!honours).then(|| cannot(&session.target.name, control))
    }

    /// Why the game cannot be played as `mode`, or `None` when it can.
    pub fn mode_blocked(&self, mode: PieMode) -> Option<String> {
        let target = self.target.as_ref()?;
        (!target.launch.takes(mode)).then(|| not_taken(target, mode))
    }

    /// Starts a session: builds the game and runs it with the Play flags.
    pub fn start(&mut self, desc: PieDesc) -> Result<PieStatus, String> {
        self.start_at(desc, Instant::now())
    }

    pub fn start_at(&mut self, desc: PieDesc, now: Instant) -> Result<PieStatus, String> {
        if let Some(why) = self.start_blocked() {
            return Err(why);
        }
        let (Some(target), Some(launcher)) = (self.target.clone(), self.launcher.as_mut()) else {
            return Err("Play is not set up.".into());
        };
        let mut notes = Vec::new();
        // A way to play the game does not take: refused when asked for by name, and the
        // game's first way instead when it is only the person's default.
        let mode = match desc.mode {
            Some(mode) if !target.launch.takes(mode) => {
                return Err(not_taken(&target, mode));
            }
            Some(mode) => mode,
            None if target.launch.takes(self.defaults.mode) => self.defaults.mode,
            None => {
                let instead = target.launch.modes[0];
                notes.push(format!(
                    "{} Play runs it as {} instead.",
                    not_taken(&target, self.defaults.mode),
                    instead.label()
                ));
                instead
            }
        };
        let run_mode = mode.run_mode()?;
        // The open level and its camera go to the game only when the level is the game's;
        // otherwise the game starts at its own default.
        let open = self.context.level.clone();
        let open_is_games = open
            .as_deref()
            .is_some_and(|level| target.owns_level(level));
        let level = match (desc.level.clone(), open) {
            (Some(level), _) => Some(level),
            (None, Some(open)) if open_is_games => Some(open),
            (None, Some(open)) => {
                notes.push(format!(
                    "The open level, {open}, is not {}'s, so the game starts at its own.",
                    target.name
                ));
                None
            }
            (None, None) => None,
        };
        let start = match desc.start_at.unwrap_or(self.defaults.start_at) {
            PieStartAt::PlayerStart => PieStart::PlayerStart,
            PieStartAt::Camera => match self.context.camera.filter(|_| open_is_games) {
                Some(camera) => PieStart::Camera(camera),
                None => {
                    notes.push(if self.context.level.is_none() {
                        "No level is open in World, so Play starts at the player start.".to_string()
                    } else {
                        format!(
                            "The editor camera is not in a level of {}, so Play starts at the player start.",
                            target.name
                        )
                    });
                    PieStart::PlayerStart
                }
            },
        };
        let note = notes.join(" ");
        let args = PieArgs {
            mode: run_mode,
            start,
            level,
            paused: desc.paused,
        };
        let mut line = args.to_args();
        line.extend(desc.args.iter().cloned());
        line.extend(target.launch.args.iter().cloned());
        let run = launcher.launch(&target, line)?;
        let id = self.next_id;
        self.next_id += 1;
        tracing::info!(target: "pie", game = %target.slug, session = id, mode = mode.as_str(), "Play: building {}", target.name);
        self.notices
            .push(PieNotice::info(format!("Building {}", target.name)));
        let session = PieSession::new(id, target, mode, run, note, desc.paused, now);
        let status = session.status(now);
        self.session = Some(session);
        Ok(status)
    }

    fn live_mut(&mut self, session_id: Option<u64>) -> Result<&mut PieSession, String> {
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| "Play has not started.".to_string())?;
        if let Some(id) = session_id.filter(|id| *id != session.id) {
            return Err(format!(
                "Session {id} is not the current one; Play is on session {}.",
                session.id
            ));
        }
        Ok(session)
    }

    pub fn pause(&mut self, session_id: Option<u64>, paused: bool) -> Result<PieStatus, String> {
        let now = Instant::now();
        let session = self.live_mut(session_id)?;
        session.pause(paused)?;
        Ok(session.status(now))
    }

    pub fn step(&mut self, session_id: Option<u64>, ticks: u32) -> Result<PieStatus, String> {
        let now = Instant::now();
        let session = self.live_mut(session_id)?;
        session.step(ticks.max(1))?;
        Ok(session.status(now))
    }

    /// Asks the game to stop; it is ended if it has not exited within `stop_timeout`.
    pub fn stop(&mut self, session_id: Option<u64>) -> Result<(PieStatus, PieNotice), String> {
        let now = Instant::now();
        let timeout = self.stop_timeout;
        let session = self.live_mut(session_id)?;
        if !session.state.is_live() {
            return Err("Play is not running.".into());
        }
        let notice = session.stop(now, timeout);
        Ok((session.status(now), notice))
    }

    /// Reads what the run did since the last call. The host calls this every frame; the
    /// `pie.*` commands call it first too, so agents see fresh state without a frame loop.
    pub fn poll(&mut self) {
        self.poll_at(Instant::now());
    }

    pub fn poll_at(&mut self, now: Instant) {
        let hello_timeout = self.hello_timeout;
        let Some(session) = self.session.as_mut() else {
            return;
        };
        for event in session.run.poll() {
            self.notices.extend(session.on_event(event, now));
        }
        self.notices.extend(session.check_time(now, hello_timeout));
    }

    /// Adds something for the host to show.
    pub fn notify(&mut self, notice: PieNotice) {
        self.notices.push(notice);
    }

    /// What happened since the host last asked, for toasts.
    pub fn take_notices(&mut self) -> Vec<PieNotice> {
        std::mem::take(&mut self.notices)
    }

    /// The current or last session's status.
    pub fn status(&self) -> Option<PieStatus> {
        self.session.as_ref().map(|s| s.status(Instant::now()))
    }

    /// The status as JSON, for commands and agents: `{"state": "idle"}` before any run.
    pub fn status_json(&self) -> Json {
        match self.status() {
            Some(status) => serde_json::to_value(status).unwrap_or(Json::Null),
            None => json!({
                "state": "idle",
                "game": self.target.as_ref().map(|t| t.slug.clone()),
                "game_name": self.target.as_ref().map(|t| t.name.clone()),
            }),
        }
    }
}
