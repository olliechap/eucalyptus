//! Play in the studio (PIE), the game's side.
//!
//! The studio runs a game as a child process. It builds the game's own binary, starts it with
//! the `--pie` flags below, and talks to it over the child's stdin and stdout, so nothing opens
//! a port. A game opts in by taking the flags out of its command line with [`PieArgs::take`]
//! and answering with a [`PieLink`]: it says hello, then reads the studio's commands.
//!
//! The protocol, version [`PROTOCOL`]:
//!
//! - **Command line**: `--pie` marks a Play run. `--pie-mode standalone` opens the game's window;
//!   `--pie-mode simulate` runs it with no window. `--pie-start player_start` (the default) or
//!   `--pie-start camera` with `--pie-camera x,y,z,yaw_deg,pitch_deg` says where the player
//!   starts. `--pie-level <path>` names the level open in the studio, relative to the project
//!   root. `--pie-paused` starts with the simulation paused. `--pie-setting key=value`, once
//!   for each, gives the run a `Session` setting (KERN-23), such as `kernel.deterministic=true`:
//!   `true` and `false` are toggles, a number is a number and anything else is text. The game
//!   checks the kernel's with the rest of its settings ([`crate::AppDesc::from_game_config`]);
//!   another module's keys are left to that module.
//! - **Game to studio**: lines on stdout that start with [`PREFIX`], each a JSON object with a
//!   `pie` field: `hello` once, first; `status` with the tick, whether it is paused and a
//!   game-specific `detail` object; `bye` before it exits. Every other line on stdout or stderr is
//!   the game's log, which the studio shows as it is.
//! - **Studio to game**: one word per line on stdin: `pause`, `resume`, `step N`, `status` and
//!   `stop`. The end of stdin means the studio has gone, and reads as `stop`.
//!
//! [`TickGate`] turns pause, resume and step into how many fixed ticks a loop may run.
//!
//! [`PieGame`] is the game's side of all of this in one call: the hello, Simulate's fixed-tick
//! loop with pause, step and stop, and the studio's stop for a window. A game supplies its name,
//! its tick rate and a [`PieSimulation`] that steps one tick and reports its state.

mod game;

pub use game::{watch_for_stop, PieGame, PieSimulation, PieStep, MAX_TICKS_PER_PASS};

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_reflect::settings::{SettingValue, Values};

/// The protocol version a game says hello with.
pub const PROTOCOL: u32 = 1;
/// The start of every protocol line a game writes to stdout.
pub const PREFIX: &str = "@pie ";

/// How a Play run shows the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieMode {
    /// The game's own window, played by a person.
    Standalone,
    /// No window: the simulation runs without a player, or with the game's own bot.
    Simulate,
}

impl PieMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PieMode::Standalone => "standalone",
            PieMode::Simulate => "simulate",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "standalone" => Some(PieMode::Standalone),
            "simulate" => Some(PieMode::Simulate),
            _ => None,
        }
    }
}

/// Where the editor camera was when Play started, in the level's metres (y up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraStart {
    pub position: [f64; 3],
    /// Degrees about +Y; 0 looks along -Z.
    pub yaw_deg: f64,
    /// Degrees; positive looks up.
    pub pitch_deg: f64,
}

/// Where the player starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PieStart {
    /// The game's own start: its player start, spawn point or first screen.
    PlayerStart,
    /// The editor camera's position, for games that can start there.
    Camera(CameraStart),
}

impl PieStart {
    pub fn as_str(&self) -> &'static str {
        match self {
            PieStart::PlayerStart => "player_start",
            PieStart::Camera(_) => "camera",
        }
    }
}

/// The PIE flags of a game's command line.
#[derive(Clone, Debug, PartialEq)]
pub struct PieArgs {
    pub mode: PieMode,
    pub start: PieStart,
    /// The level open in the studio, relative to the project root, such as
    /// `engine/content/world/sample/cells/main`. A game that cannot open it plays its default.
    pub level: Option<String>,
    /// Start with the simulation paused, waiting for `step` or `resume`.
    pub paused: bool,
    /// The run's `Session` settings (`--pie-setting key=value`), layered last over the game's
    /// own and never saved.
    pub settings: Values,
}

impl Default for PieArgs {
    fn default() -> Self {
        Self {
            mode: PieMode::Standalone,
            start: PieStart::PlayerStart,
            level: None,
            paused: false,
            settings: Values::new(),
        }
    }
}

impl PieArgs {
    /// The flags, as the studio passes them.
    pub fn to_args(&self) -> Vec<String> {
        let mut out = vec![
            "--pie".to_string(),
            "--pie-mode".into(),
            self.mode.as_str().into(),
            "--pie-start".into(),
            self.start.as_str().into(),
        ];
        if let PieStart::Camera(camera) = &self.start {
            let [x, y, z] = camera.position;
            out.push("--pie-camera".into());
            out.push(format!(
                "{x},{y},{z},{},{}",
                camera.yaw_deg, camera.pitch_deg
            ));
        }
        if let Some(level) = &self.level {
            out.push("--pie-level".into());
            out.push(level.clone());
        }
        if self.paused {
            out.push("--pie-paused".into());
        }
        for (key, value) in self.settings.iter() {
            out.push("--pie-setting".into());
            out.push(format!("{key}={}", setting_text(value)));
        }
        out
    }

    /// Takes the PIE flags out of a command line and returns them with the rest, in order, for
    /// the game's own parser. `None` when there is no `--pie`.
    pub fn take(
        args: impl IntoIterator<Item = String>,
    ) -> Result<(Option<PieArgs>, Vec<String>), String> {
        let mut pie = false;
        let mut out = PieArgs::default();
        let mut start = "player_start".to_string();
        let mut camera: Option<CameraStart> = None;
        let mut any_flag = None;
        let mut rest = Vec::new();
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            if !arg.starts_with("--pie") {
                rest.push(arg);
                continue;
            }
            let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
            match arg.as_str() {
                "--pie" => pie = true,
                "--pie-mode" => {
                    let text = value("--pie-mode")?;
                    out.mode = PieMode::parse(&text)
                        .ok_or(format!("--pie-mode is standalone or simulate, not {text}"))?;
                }
                "--pie-start" => start = value("--pie-start")?,
                "--pie-camera" => camera = Some(parse_camera(&value("--pie-camera")?)?),
                "--pie-level" => out.level = Some(value("--pie-level")?),
                "--pie-paused" => out.paused = true,
                "--pie-setting" => {
                    let text = value("--pie-setting")?;
                    let (key, value) = text
                        .split_once('=')
                        .filter(|(key, _)| !key.is_empty())
                        .ok_or(format!("--pie-setting is key=value, not {text}"))?;
                    out.settings.set(key, parse_setting(value));
                }
                other => return Err(format!("unknown Play flag {other}")),
            }
            if arg != "--pie" {
                any_flag = Some(arg);
            }
        }
        if !pie {
            return match any_flag {
                Some(flag) => Err(format!("{flag} needs --pie")),
                None => Ok((None, rest)),
            };
        }
        out.start = match (start.as_str(), camera) {
            ("player_start", _) => PieStart::PlayerStart,
            ("camera", Some(camera)) => PieStart::Camera(camera),
            ("camera", None) => return Err("--pie-start camera needs --pie-camera".into()),
            (other, _) => {
                return Err(format!(
                    "--pie-start is player_start or camera, not {other}"
                ))
            }
        };
        Ok((Some(out), rest))
    }
}

/// A `--pie-setting` value: `true` and `false` are toggles, a whole number an integer, another
/// number a float, and anything else text.
fn parse_setting(text: &str) -> SettingValue {
    match text {
        "true" => SettingValue::Bool(true),
        "false" => SettingValue::Bool(false),
        _ => text
            .parse::<i64>()
            .map(SettingValue::Int)
            .or_else(|_| text.parse::<f64>().map(SettingValue::Float))
            .unwrap_or_else(|_| SettingValue::Text(text.to_string())),
    }
}

/// The text [`parse_setting`] reads back as `value`.
fn setting_text(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(on) => on.to_string(),
        SettingValue::Int(v) => v.to_string(),
        SettingValue::Float(v) if v.fract() == 0.0 && v.is_finite() => format!("{v:.1}"),
        SettingValue::Float(v) => v.to_string(),
        SettingValue::Text(text) => text.clone(),
    }
}

fn parse_camera(text: &str) -> Result<CameraStart, String> {
    let numbers: Vec<f64> = text
        .split(',')
        .map(|part| part.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|e| format!("--pie-camera: {e}"))?;
    match numbers.as_slice() {
        [x, y, z, yaw, pitch] if numbers.iter().all(|n| n.is_finite()) => Ok(CameraStart {
            position: [*x, *y, *z],
            yaw_deg: *yaw,
            pitch_deg: *pitch,
        }),
        _ => Err("--pie-camera is x,y,z,yaw_deg,pitch_deg".into()),
    }
}

/// What the studio asks of a running game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieCommand {
    /// Stop running fixed ticks; keep drawing.
    Pause,
    Resume,
    /// Pause, then run exactly this many ticks.
    Step(u32),
    /// Send a `status` line now.
    Status,
    /// Say bye and exit.
    Stop,
    /// Leave the player's camera for a free camera, with the game still running or paused.
    Eject,
    /// Back to the player's camera.
    Possess,
}

impl PieCommand {
    /// One line of stdin, without its newline.
    pub fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        let command = match words.next()? {
            "pause" => PieCommand::Pause,
            "resume" => PieCommand::Resume,
            "status" => PieCommand::Status,
            "stop" => PieCommand::Stop,
            "eject" => PieCommand::Eject,
            "possess" => PieCommand::Possess,
            "step" => {
                let ticks = match words.next() {
                    Some(n) => n.parse().ok().filter(|n| *n > 0)?,
                    None => 1,
                };
                PieCommand::Step(ticks)
            }
            _ => return None,
        };
        words.next().is_none().then_some(command)
    }

    /// The line the studio writes, without its newline.
    pub fn line(&self) -> String {
        match self {
            PieCommand::Pause => "pause".into(),
            PieCommand::Resume => "resume".into(),
            PieCommand::Step(n) => format!("step {n}"),
            PieCommand::Status => "status".into(),
            PieCommand::Stop => "stop".into(),
            PieCommand::Eject => "eject".into(),
            PieCommand::Possess => "possess".into(),
        }
    }
}

/// What a game says first: what it is and which of the studio's controls it honours.
#[derive(Clone, Debug, PartialEq)]
pub struct Hello {
    /// The game's name, as people read it.
    pub game: String,
    /// It opened a window.
    pub window: bool,
    /// It honours `pause` and `resume`.
    pub pause: bool,
    /// It honours `step`.
    pub step: bool,
    /// It honours `eject` and `possess`: its window can leave the player's camera for a free
    /// one. Sent only when true, so older studios read the hello as before.
    pub eject: bool,
    /// Where the player started: `player_start` or `camera`.
    pub start: String,
    /// The level it opened, or `None` when it played its own default.
    pub level: Option<String>,
    /// Fixed ticks per second, when it runs a fixed tick.
    pub tick_hz: Option<u32>,
    /// One sentence for the person, such as why it did not start at the camera.
    pub note: String,
}

impl Hello {
    /// The protocol line, with its prefix and without a newline.
    pub fn line(&self) -> String {
        let mut json = JsonObject::new("hello");
        json.num("protocol", u64::from(PROTOCOL));
        json.str("game", &self.game);
        json.bool("window", self.window);
        json.bool("pause", self.pause);
        json.bool("step", self.step);
        if self.eject {
            json.bool("eject", true);
        }
        json.str("start", &self.start);
        match &self.level {
            Some(level) => json.str("level", level),
            None => json.raw("level", "null"),
        }
        if let Some(hz) = self.tick_hz {
            json.num("tick_hz", u64::from(hz));
        }
        json.str("note", &self.note);
        json.finish()
    }
}

/// A `status` line: the tick, whether the simulation is paused, and the game's own facts as a
/// JSON object (`detail`), such as the round and where the player is.
pub fn status_line(tick: Option<u64>, paused: bool, detail: Option<&str>) -> String {
    let mut json = JsonObject::new("status");
    match tick {
        Some(tick) => json.num("tick", tick),
        None => json.raw("tick", "null"),
    }
    json.bool("paused", paused);
    if let Some(detail) = detail.map(str::trim).filter(|d| d.starts_with('{')) {
        json.raw("detail", detail);
    }
    json.finish()
}

/// A `camera` line: whether the window shows a free camera (`eject`) or the player's
/// (`possess`), sent when that changes.
pub fn camera_line(ejected: bool) -> String {
    let mut json = JsonObject::new("camera");
    json.bool("ejected", ejected);
    json.finish()
}

/// A `bye` line: the exit code the game is about to exit with, and why.
pub fn bye_line(code: i32, reason: &str) -> String {
    let mut json = JsonObject::new("bye");
    json.raw("code", &code.to_string());
    json.str("reason", reason);
    json.finish()
}

/// Writes one protocol object without a JSON dependency: the kernel has none.
struct JsonObject(String);

impl JsonObject {
    fn new(kind: &str) -> Self {
        let mut out = Self(format!("{PREFIX}{{"));
        out.str("pie", kind);
        out
    }

    fn key(&mut self, key: &str) {
        if !self.0.ends_with('{') {
            self.0.push(',');
        }
        self.0.push_str(&quote(key));
        self.0.push(':');
    }

    fn str(&mut self, key: &str, value: &str) {
        self.key(key);
        self.0.push_str(&quote(value));
    }

    fn num(&mut self, key: &str, value: u64) {
        self.key(key);
        self.0.push_str(&value.to_string());
    }

    fn bool(&mut self, key: &str, value: bool) {
        self.key(key);
        self.0.push_str(if value { "true" } else { "false" });
    }

    /// A value that is already JSON.
    fn raw(&mut self, key: &str, json: &str) {
        self.key(key);
        // One protocol message is one line.
        self.0.push_str(&json.replace(['\n', '\r'], " "));
    }

    fn finish(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// A JSON string literal.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// The game's end of the studio's control channel.
pub struct PieLink {
    commands: Receiver<PieCommand>,
    out: Writer,
    /// Set once `Stop` has been returned: the link says stop from then on, whenever the
    /// reader thread drops its sender.
    stopped: Cell<bool>,
}

impl PieLink {
    /// Says hello on stdout and reads the studio's commands from stdin on a thread.
    pub fn connect(hello: &Hello) -> PieLink {
        Self::with_io(hello, BufReader::new(std::io::stdin()), std::io::stdout())
    }

    /// The same over any reader and writer, for tests.
    pub fn with_io(
        hello: &Hello,
        input: impl BufRead + Send + 'static,
        output: impl Write + Send + 'static,
    ) -> PieLink {
        let out: Writer = Arc::new(Mutex::new(Box::new(output)));
        // Hello first, before the reader thread can write a line of its own.
        write_line(&out, &hello.line());
        let (tx, commands) = channel();
        let unknown = Arc::clone(&out);
        // Guarded, so a stack overflow here writes a crash report (KERN-42).
        let spawned = euc_platform::spawn_guarded(
            std::thread::Builder::new().name("pie-stdin".into()),
            move || {
                for line in input.lines() {
                    let Ok(line) = line else { break };
                    if line.trim().is_empty() {
                        continue;
                    }
                    match PieCommand::parse(&line) {
                        Some(command) => {
                            if tx.send(command).is_err() {
                                return;
                            }
                        }
                        None => write_line(
                            &unknown,
                            &format!("pie: ignored an unknown command: {}", line.trim()),
                        ),
                    }
                }
                // The studio closed stdin or went away: stop.
                let _ = tx.send(PieCommand::Stop);
            },
        );
        if spawned.is_err() {
            // No reader thread: nothing can ask this run to stop, so it ends with its window.
            write_line(&out, "pie: could not read the studio's commands");
        }
        PieLink {
            commands,
            out,
            stopped: Cell::new(false),
        }
    }

    /// The commands that arrived since the last call, without waiting.
    pub fn poll(&self) -> Vec<PieCommand> {
        let mut out = Vec::new();
        if self.stopped.get() {
            out.push(PieCommand::Stop);
            return out;
        }
        loop {
            match self.commands.try_recv() {
                Ok(command) => out.push(command),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if out.last() != Some(&PieCommand::Stop) {
                        out.push(PieCommand::Stop);
                    }
                    break;
                }
            }
        }
        if out.contains(&PieCommand::Stop) {
            self.stopped.set(true);
        }
        out
    }

    /// Waits up to `timeout` for the next command, for a paused loop with nothing to do.
    pub fn wait(&self, timeout: Duration) -> Option<PieCommand> {
        if self.stopped.get() {
            return Some(PieCommand::Stop);
        }
        let command = match self.commands.recv_timeout(timeout) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => PieCommand::Stop,
        };
        if command == PieCommand::Stop {
            self.stopped.set(true);
        }
        Some(command)
    }

    /// Sends a `status` line.
    pub fn status(&self, tick: Option<u64>, paused: bool, detail: Option<&str>) {
        self.send(&status_line(tick, paused, detail));
    }

    /// Sends a `camera` line.
    pub fn camera(&self, ejected: bool) {
        self.send(&camera_line(ejected));
    }

    /// Sends a `bye` line. Call it just before exiting.
    pub fn bye(&self, code: i32, reason: &str) {
        self.send(&bye_line(code, reason));
    }

    /// Writes one line and flushes it.
    pub fn send(&self, line: &str) {
        write_line(&self.out, line);
    }
}

fn write_line(out: &Writer, line: &str) {
    let mut out = out.lock().unwrap_or_else(|p| p.into_inner());
    // A studio that has gone cannot read it; there is nobody to tell.
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Pause, resume and step for a fixed-tick loop: how many of the ticks due may run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickGate {
    paused: bool,
    /// Ticks asked for by `step` and not run yet.
    steps: u32,
}

impl TickGate {
    pub fn new(paused: bool) -> Self {
        Self { paused, steps: 0 }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Ticks asked for by `step` and not run yet.
    pub fn pending_steps(&self) -> u32 {
        self.steps
    }

    /// Applies pause, resume or step. Returns true when the gate changed. Step pauses first, so
    /// the game stops after the ticks it was asked for.
    pub fn apply(&mut self, command: PieCommand) -> bool {
        let before = *self;
        match command {
            PieCommand::Pause => self.paused = true,
            PieCommand::Resume => {
                self.paused = false;
                self.steps = 0;
            }
            PieCommand::Step(n) => {
                self.paused = true;
                self.steps = self.steps.saturating_add(n);
            }
            PieCommand::Status | PieCommand::Stop | PieCommand::Eject | PieCommand::Possess => {}
        }
        *self != before
    }

    /// How many ticks may run now, at most `max`: the `due` ticks while running; while paused,
    /// the steps still asked for, whatever is due.
    pub fn allow(&mut self, due: u32, max: u32) -> u32 {
        if !self.paused {
            return due.min(max);
        }
        let n = self.steps.min(max);
        self.steps -= n;
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_round_trip_and_leave_the_rest_in_order() {
        let mut args = PieArgs {
            mode: PieMode::Simulate,
            start: PieStart::Camera(CameraStart {
                position: [1.5, -2.0, 30.25],
                yaw_deg: 90.0,
                pitch_deg: -10.5,
            }),
            level: Some("engine/content/world/sample/cells/main".into()),
            paused: true,
            settings: Values::new(),
        };
        args.settings
            .set("kernel.deterministic", SettingValue::Bool(true));
        args.settings
            .set("kernel.shuffle_seed", SettingValue::Int(7));
        args.settings.set("net.lag_ms", SettingValue::Float(80.0));
        args.settings
            .set("net.name", SettingValue::Text("a b".into()));
        let mut line = strings(&["--round", "2"]);
        line.extend(args.to_args());
        line.push("--silent".into());
        let (taken, rest) = PieArgs::take(line).unwrap();
        assert_eq!(taken, Some(args));
        assert_eq!(rest, strings(&["--round", "2", "--silent"]));

        let (none, rest) = PieArgs::take(strings(&["--headless", "--bot"])).unwrap();
        assert_eq!(none, None);
        assert_eq!(rest.len(), 2);
        let (plain, _) = PieArgs::take(strings(&["--pie"])).unwrap();
        assert_eq!(plain, Some(PieArgs::default()));
    }

    #[test]
    fn bad_flags_say_what_is_wrong() {
        for (args, wanted) in [
            (vec!["--pie-mode", "simulate"], "needs --pie"),
            (
                vec!["--pie", "--pie-mode", "split"],
                "standalone or simulate",
            ),
            (vec!["--pie", "--pie-start", "camera"], "needs --pie-camera"),
            (vec!["--pie", "--pie-camera", "1,2"], "x,y,z"),
            (vec!["--pie", "--pie-level"], "needs a value"),
            (vec!["--pie", "--pie-turbo"], "unknown Play flag"),
            (
                vec!["--pie", "--pie-setting", "kernel.deterministic"],
                "key=value",
            ),
            (vec!["--pie", "--pie-setting", "=1"], "key=value"),
        ] {
            let error = PieArgs::take(strings(&args)).unwrap_err();
            assert!(error.contains(wanted), "{args:?}: {error}");
        }
    }

    #[test]
    fn commands_parse_from_their_lines() {
        for command in [
            PieCommand::Pause,
            PieCommand::Resume,
            PieCommand::Step(12),
            PieCommand::Status,
            PieCommand::Stop,
            PieCommand::Eject,
            PieCommand::Possess,
        ] {
            assert_eq!(PieCommand::parse(&command.line()), Some(command));
        }
        assert_eq!(PieCommand::parse("step"), Some(PieCommand::Step(1)));
        assert_eq!(PieCommand::parse("  pause  "), Some(PieCommand::Pause));
        for bad in ["step 0", "step x", "jump", "pause now", ""] {
            assert_eq!(PieCommand::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn protocol_lines_are_one_json_object_each() {
        let hello = Hello {
            game: "Sky \"Pool\" Drop".into(),
            window: false,
            pause: true,
            step: true,
            eject: false,
            start: "player_start".into(),
            level: None,
            tick_hz: Some(60),
            note: "One scene;\nno levels.".into(),
        };
        let line = hello.line();
        assert!(line.starts_with(PREFIX));
        assert!(!line.contains('\n'));
        assert_eq!(
            line,
            "@pie {\"pie\":\"hello\",\"protocol\":1,\"game\":\"Sky \\\"Pool\\\" Drop\",\"window\":false,\"pause\":true,\"step\":true,\"start\":\"player_start\",\"level\":null,\"tick_hz\":60,\"note\":\"One scene;\\nno levels.\"}"
        );
        assert_eq!(
            status_line(Some(42), true, Some("{\"round\": 1}")),
            "@pie {\"pie\":\"status\",\"tick\":42,\"paused\":true,\"detail\":{\"round\": 1}}"
        );
        assert_eq!(
            status_line(None, false, Some("not json")),
            "@pie {\"pie\":\"status\",\"tick\":null,\"paused\":false}"
        );
        assert_eq!(
            camera_line(true),
            "@pie {\"pie\":\"camera\",\"ejected\":true}"
        );
        let ejects = Hello {
            eject: true,
            ..hello.clone()
        };
        assert!(ejects
            .line()
            .contains(",\"step\":true,\"eject\":true,\"start\""));
        assert_eq!(
            bye_line(-1, "stopped"),
            "@pie {\"pie\":\"bye\",\"code\":-1,\"reason\":\"stopped\"}"
        );
    }

    /// A writer the test can read back.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_link_says_hello_reads_commands_and_stops_at_the_end_of_input() {
        let out = Shared::default();
        let hello = Hello {
            game: "Test".into(),
            window: false,
            pause: true,
            step: true,
            eject: false,
            start: "player_start".into(),
            level: None,
            tick_hz: None,
            note: String::new(),
        };
        let input = std::io::Cursor::new(b"pause\nstep 3\nfly\nstatus\n".to_vec());
        let link = PieLink::with_io(&hello, input, out.clone());
        let mut got = Vec::new();
        while got.last() != Some(&PieCommand::Stop) {
            match link.wait(Duration::from_secs(5)) {
                Some(command) => got.push(command),
                None => panic!("no command arrived; got {got:?}"),
            }
        }
        assert_eq!(
            got,
            [
                PieCommand::Pause,
                PieCommand::Step(3),
                PieCommand::Status,
                PieCommand::Stop
            ]
        );
        link.status(Some(3), true, None);
        link.bye(0, "stopped");
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("@pie {\"pie\":\"hello\""));
        assert!(lines.contains(&"pie: ignored an unknown command: fly"));
        assert!(lines.iter().any(|l| l.contains("\"tick\":3")));
        assert!(lines.last().unwrap().contains("\"bye\""));
        assert_eq!(
            link.poll(),
            [PieCommand::Stop],
            "a closed link keeps saying stop"
        );
    }

    #[test]
    fn a_link_that_said_stop_keeps_saying_stop() {
        // The studio says stop and keeps its end open, so the reader thread holds its sender:
        // only the latch makes later calls say stop.
        let hello = Hello {
            game: "Test".into(),
            window: false,
            pause: true,
            step: true,
            eject: false,
            start: String::new(),
            level: None,
            tick_hz: None,
            note: String::new(),
        };
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"stop\n").unwrap();
        let link = PieLink::with_io(&hello, BufReader::new(reader), std::io::sink());
        assert_eq!(link.wait(Duration::from_secs(5)), Some(PieCommand::Stop));
        assert_eq!(link.poll(), [PieCommand::Stop]);
        assert_eq!(link.poll(), [PieCommand::Stop]);
        assert_eq!(link.wait(Duration::ZERO), Some(PieCommand::Stop));
        // `writer` stays open to here, the end of its scope.
    }

    #[test]
    fn the_gate_runs_due_ticks_or_only_the_steps_asked_for() {
        let mut gate = TickGate::new(false);
        assert_eq!(gate.allow(3, 8), 3);
        assert_eq!(gate.allow(20, 8), 8, "never more than max at once");
        assert!(gate.apply(PieCommand::Pause));
        assert!(
            !gate.apply(PieCommand::Pause),
            "pausing twice changes nothing"
        );
        assert_eq!(gate.allow(5, 8), 0);
        gate.apply(PieCommand::Step(10));
        assert_eq!(
            gate.allow(0, 8),
            8,
            "steps run whether or not ticks are due"
        );
        assert_eq!(gate.pending_steps(), 2);
        assert_eq!(gate.allow(0, 8), 2);
        assert_eq!(gate.allow(4, 8), 0);
        assert!(gate.paused());
        gate.apply(PieCommand::Step(1));
        gate.apply(PieCommand::Resume);
        assert_eq!(gate.pending_steps(), 0, "resume drops steps not run");
        assert_eq!(gate.allow(2, 8), 2);
        // Step while running pauses after the steps.
        gate.apply(PieCommand::Step(1));
        assert_eq!(gate.allow(4, 8), 1);
        assert_eq!(gate.allow(4, 8), 0);
    }
}
