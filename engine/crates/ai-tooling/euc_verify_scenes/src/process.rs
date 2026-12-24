//! The one launcher of `eucalyptus-session` children (MCP-23, C4 as amended by the PR 2
//! layering addendum, L3): `euc_engine_mcp`'s process sessions, its UDP sessions and the net
//! soak all start their children here, and nothing else in those crates builds a
//! [`std::process::Command`] for a session child.
//!
//! - **What a caller can choose.** Only the [`Launcher`] (the binary, the project root and the
//!   worker count, which each host builds from its own configuration, never from tool input),
//!   the game plugin library a process session loads, and the memory limit. A caller cannot add
//!   arguments or environment, and a [`Child`] is only ever the process it started.
//! - **The protocol.** One JSON line in for each call (`{"tool": ..., "args": {...}}`, with
//!   `"replay": true` on a call the host replays from a call log, MCP-40), one answer line
//!   out: `{"ok": ...}` or `{"error": ...}`. Any other line a child prints, such as a game's `println!`, goes to the
//!   host's stderr.
//! - **Limits and cleanup.** `Child::receive` stops a child past its deadline or its memory
//!   limit. The thread reading a child's stdout bounds what it holds unread itself (a line at
//!   most [`MAX_LINE_BYTES`], at most [`MAX_UNREAD_LINES`] lines and [`MAX_UNREAD_BYTES`]
//!   bytes): past either it stops reading, and the next call kills the child naming the bound. [`Child::kill`] kills and reaps; a child whose stdin closes exits by itself, so none
//!   outlives a killed host.

// Process control waits on wall time (deadlines, the open budget), never simulation time; the
// scene in `soak` stays under the lint.
#![allow(clippy::disallowed_methods)]
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Starts the WebTransport gateway a UDP session's browser clients share (VER-34,
/// [`crate::gateway`]) in a process group of its own, with `args` its host built, stdout and
/// stderr piped for the host to read. It is started here so this file stays the one place
/// these crates build a [`std::process::Command`].
pub(crate) fn spawn_gateway(exe: &Path, args: &[String]) -> Result<std::process::Child, String> {
    let mut command = Command::new(exe);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start the gateway {}: {e}", exe.display()))
}

/// Sends SIGINT to the process `pid` (unix; nothing elsewhere).
pub(crate) fn interrupt(pid: u32) {
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .stderr(Stdio::null())
        .status();
    #[cfg(not(unix))]
    let _ = pid;
}

/// Sends SIGKILL to the process group `pid` leads (unix; nothing elsewhere).
pub(crate) fn kill_group(pid: u32) {
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stderr(Stdio::null())
        .status();
    #[cfg(not(unix))]
    let _ = pid;
}

/// The exit code of a session child that went over its memory limit.
pub const EXIT_MEMORY: i32 = 3;
/// The exit code of a UDP session child whose session's wall time ran out.
pub const EXIT_WALL: i32 = 4;
/// The field of a call line that says the host replays the call from a call log (MCP-40):
/// `true` on a line [`Child::call_replayed`] writes, absent on every other.
pub const REPLAY_FIELD: &str = "replay";

/// Which binary children run and what every child is told: built by each host from its own
/// configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launcher {
    /// The `eucalyptus-session` binary.
    pub exe: PathBuf,
    /// The project root, passed to each child.
    pub root: PathBuf,
    /// Deterministic job workers of each child's world.
    pub workers: usize,
}

/// How a browser client's child starts in a mixed UDP session (VER-34): a program that speaks
/// the same lines as an `eucalyptus-session` child and drives a browser page through the
/// WebTransport gateway. `xtask soak net --web-clients` builds it from its own tree, never from
/// tool input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLauncher {
    pub exe: PathBuf,
    pub args: Vec<String>,
    /// Where each browser client's child writes its transcript, `web-client-<index>.log`:
    /// what it gave the page and what the page and its servers printed, which the host checks
    /// for the session key (VER-34).
    pub transcripts: Option<PathBuf>,
    /// The WebTransport gateway the host starts once for every browser client (#1044 review
    /// C6); without it each child runs its own.
    pub gateway: Option<PathBuf>,
}

/// What a browser client's child is told about the shared gateway: the port to serve its page
/// on (an origin the gateway allows) and the gateway's address and certificate hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebGatewayArgs {
    pub page_port: u16,
    pub url: String,
    pub hash: String,
}

/// A browser client's transcript in `dir` (VER-34).
pub fn transcript_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("web-client-{index}.log"))
}

/// How long a browser client's child may take to stop its browser, gateway and services once
/// its stdin closes (each is given 10 s).
pub const WEB_CHILD_GRACE: Duration = Duration::from_secs(30);

/// One `eucalyptus-session` child. Dropping it kills and reaps it (#446 review F3). A caller
/// can only start it, ask it calls and kill it: what it is sent is this crate's to write, so no
/// caller can write a networked session's first line itself (F2).
pub struct Child {
    process: std::process::Child,
    /// `None` once closed, as a browser client's child is before it is killed.
    stdin: Option<ChildStdin>,
    /// A browser client's child (VER-34) runs in a process group of its own with the browser,
    /// the gateway and the services it starts. To stop it, its stdin is closed and it is given
    /// this long to stop them and print their last lines; then the whole group is killed.
    group_grace: Option<Duration>,
    /// The child's stdout, a line at a time, until a line over [`MAX_LINE_BYTES`] or more
    /// unread than [`MAX_UNREAD_LINES`] or [`MAX_UNREAD_BYTES`], after which nothing more is
    /// read; disconnected when the child exits.
    lines: Receiver<Line>,
    /// What the reader has queued and nobody has read yet (#465 F1).
    unread: Arc<Unread>,
}

/// One thing the reader thread passes on.
enum Line {
    Text(String),
    /// A line over [`MAX_LINE_BYTES`]: the reader stopped.
    Overlong,
    /// More unread than [`MAX_UNREAD_LINES`] or [`MAX_UNREAD_BYTES`]: the reader stopped.
    Overflow,
}

/// The lines and bytes the reader has queued and the host has not read.
#[derive(Default)]
struct Unread {
    lines: AtomicUsize,
    bytes: AtomicUsize,
}

/// The most lines a child may have written that the host has not read yet (#465 F1): past it the
/// reader stops, and the next receive kills the child. Its bytes are bounded by
/// [`MAX_UNREAD_BYTES`], each line by [`MAX_LINE_BYTES`].
pub const MAX_UNREAD_LINES: usize = 1024;
/// The most bytes of lines a child may have written that the host has not read yet (#465 F1).
pub const MAX_UNREAD_BYTES: usize = 64 << 20;

/// The error of a wait that ended because the host was asked to stop (MCP-45).
pub(crate) const HOST_STOPPED: &str = "its host was asked to stop";

impl Child {
    /// Starts a child with `launcher`'s binary, loading the game plugin library `plugin` if
    /// any, held to `memory_mb`. The error says why it did not start.
    pub fn spawn(
        launcher: &Launcher,
        plugin: Option<&Path>,
        memory_mb: u64,
    ) -> Result<Self, String> {
        let mut command = Command::new(&launcher.exe);
        command
            .arg("--root")
            .arg(&launcher.root)
            .args(["--memory-mb", &memory_mb.to_string()])
            .args(["--workers", &launcher.workers.to_string()]);
        if let Some(plugin) = plugin {
            command.arg("--plugin").arg(plugin);
        }
        Self::start(command, &launcher.exe)
    }

    /// Starts a browser client's child (VER-34): `web`'s program with its arguments and the
    /// memory limit, which holds the child's own process, not the browser it drives.
    pub fn spawn_web(
        web: &WebLauncher,
        index: usize,
        memory_mb: u64,
        gateway: Option<WebGatewayArgs>,
    ) -> Result<Self, String> {
        let mut command = Command::new(&web.exe);
        command
            .args(&web.args)
            .args(["--memory-mb", &memory_mb.to_string()]);
        if let Some(dir) = &web.transcripts {
            command.arg("--transcript").arg(transcript_path(dir, index));
        }
        if let Some(g) = gateway {
            command
                .args(["--page-port", &g.page_port.to_string()])
                .args(["--gateway-url", &g.url])
                .args(["--gateway-hash", &g.hash]);
        }
        Self::start_group(command, &web.exe, WEB_CHILD_GRACE)
    }

    /// Starts `command` in a process group of its own, stopped as [`Self::kill`] says.
    fn start_group(command: Command, exe: &Path, grace: Duration) -> Result<Self, String> {
        #[cfg(unix)]
        let command = {
            use std::os::unix::process::CommandExt;
            let mut command = command;
            command.process_group(0);
            command
        };
        let mut child = Self::start(command, exe)?;
        child.group_grace = Some(grace);
        Ok(child)
    }

    fn start(mut command: Command, exe: &Path) -> Result<Self, String> {
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| {
                format!(
                    "could not start {} for a process session: {err}",
                    exe.display()
                )
            })?;
        let stdin = process.stdin.take().expect("stdin is piped");
        let stdout = process.stdout.take().expect("stdout is piped");
        let (send, lines) = mpsc::channel();
        let unread = Arc::new(Unread::default());
        let queued = Arc::clone(&unread);
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let mut bytes = Vec::new();
                let read = (&mut stdout)
                    .take(MAX_LINE_BYTES as u64 + 1)
                    .read_until(b'\n', &mut bytes);
                match read {
                    Ok(0) | Err(_) => break,
                    Ok(_) if bytes.last() != Some(&b'\n') && bytes.len() > MAX_LINE_BYTES => {
                        // An overlong line: the child is told nothing more is read.
                        let _ = send.send(Line::Overlong);
                        break;
                    }
                    Ok(_) => {
                        while bytes.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                            bytes.pop();
                        }
                        let line = String::from_utf8_lossy(&bytes).into_owned();
                        // The queue is bounded here, in the reader, whatever the host is doing
                        // (#465 F1): a child that writes faster than it is read is stopped.
                        let lines = queued.lines.fetch_add(1, Ordering::AcqRel) + 1;
                        let bytes =
                            queued.bytes.fetch_add(line.len(), Ordering::AcqRel) + line.len();
                        if lines > MAX_UNREAD_LINES || bytes > MAX_UNREAD_BYTES {
                            let _ = send.send(Line::Overflow);
                            break;
                        }
                        if send.send(Line::Text(line)).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok(Self {
            process,
            stdin: Some(stdin),
            group_grace: None,
            lines,
            unread,
        })
    }

    pub fn pid(&self) -> u32 {
        self.process.id()
    }

    /// Runs one call in the child: its answer line (`{"ok": ...}` or `{"error": ...}`).
    /// `Err` when the child is gone or had to be stopped; the child is then dead and reaped.
    pub fn call(
        &mut self,
        tool: &str,
        args: &Value,
        deadline: Instant,
        memory_mb: u64,
    ) -> Result<Value, String> {
        self.send(&json!({ "tool": tool, "args": args }))?;
        self.receive(deadline, memory_mb)
    }

    /// [`Child::call`] for a call the host replays from a call log (MCP-40): its line carries
    /// [`REPLAY_FIELD`], so the child runs it in a replay context, without the wall budget of a
    /// live networked stepping call. Only a host replaying a log calls this; a tool's arguments
    /// go under `args` and cannot set the field.
    pub fn call_replayed(
        &mut self,
        tool: &str,
        args: &Value,
        deadline: Instant,
        memory_mb: u64,
    ) -> Result<Value, String> {
        self.send(&json!({ "tool": tool, "args": args, REPLAY_FIELD: true }))?;
        self.receive(deadline, memory_mb)
    }

    /// Writes one line to the child. `Err` when the child is gone; it is then reaped.
    pub(crate) fn send(&mut self, line: &Value) -> Result<(), String> {
        let written = match &mut self.stdin {
            Some(stdin) => writeln!(stdin, "{line}").and_then(|()| stdin.flush()),
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        };
        if written.is_err() {
            return Err(self.past_a_bound().unwrap_or_else(|| self.ended()));
        }
        Ok(())
    }

    /// The bound the reader stopped at, if it did, with the child killed and reaped: once the
    /// reader stops, the child dies of a closed pipe, and its error is the bound, not that
    /// (#465 F1).
    fn past_a_bound(&mut self) -> Option<String> {
        while let Ok(line) = self.lines.try_recv() {
            if let Some(why) = self.take(line) {
                self.kill();
                return Some(why);
            }
        }
        None
    }

    /// Counts a line as read; the bound for a line that says the reader stopped.
    fn take(&self, line: Line) -> Option<String> {
        match line {
            Line::Text(text) => {
                self.unread.lines.fetch_sub(1, Ordering::AcqRel);
                self.unread.bytes.fetch_sub(text.len(), Ordering::AcqRel);
                None
            }
            Line::Overlong => Some(format!("it wrote a line over {MAX_LINE_BYTES} bytes")),
            Line::Overflow => Some(format!(
                "it wrote more than {MAX_UNREAD_LINES} lines or {} MiB that were not read",
                MAX_UNREAD_BYTES >> 20
            )),
        }
    }

    /// Waits for the child's answer line to the line sent last, stopping the child past
    /// `deadline` or `memory_mb`.
    pub(crate) fn receive(&mut self, deadline: Instant, memory_mb: u64) -> Result<Value, String> {
        self.receive_with(deadline, memory_mb, &|| false, None)
    }

    /// As [`Child::receive`], but stops the child and gives up once `stopped` says the host was
    /// asked to stop (MCP-45), looked at every 100 ms.
    pub(crate) fn receive_unless(
        &mut self,
        deadline: Instant,
        memory_mb: u64,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Value, String> {
        self.receive_with(deadline, memory_mb, stopped, None)
    }

    /// As [`Child::receive`], and also collects the record lines (`{"record": ...}`) the child
    /// writes before its answer, within `limits` (L6): a record line over its size, or more
    /// record lines than the child has left, stops the child with an error.
    pub(crate) fn receive_records(
        &mut self,
        deadline: Instant,
        memory_mb: u64,
        limits: &mut RecordLimits,
    ) -> Result<(Value, Vec<Value>), String> {
        let mut records = Vec::new();
        let answer =
            self.receive_with(deadline, memory_mb, &|| false, Some((limits, &mut records)))?;
        Ok((answer, records))
    }

    fn receive_with(
        &mut self,
        deadline: Instant,
        memory_mb: u64,
        stopped: &dyn Fn() -> bool,
        mut records: Option<(&mut RecordLimits, &mut Vec<Value>)>,
    ) -> Result<Value, String> {
        loop {
            match self.lines.recv_timeout(Duration::from_millis(100)) {
                Ok(Line::Text(line)) => {
                    self.unread.lines.fetch_sub(1, Ordering::AcqRel);
                    self.unread.bytes.fetch_sub(line.len(), Ordering::AcqRel);
                    if let Some(answer) = answer_line(&line) {
                        return Ok(answer);
                    }
                    match (record_line(&line), records.as_mut()) {
                        (Some(record), Some((limits, out))) => {
                            if let Err(why) = limits.take(line.len()) {
                                self.kill();
                                return Err(why);
                            }
                            out.push(record);
                        }
                        // A record nobody asked for, or anything else on stdout, such as a
                        // game's `println!`, goes to stderr; a record is never shown there.
                        (Some(_), None) => eprintln!("(a record line nobody asked for)"),
                        (None, _) => eprintln!("{line}"),
                    }
                }
                Ok(stopped) => {
                    let why = self.take(stopped).unwrap_or_default();
                    self.kill();
                    return Err(why);
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.ended()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if stopped() {
                self.kill();
                return Err(HOST_STOPPED.into());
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
            Ok(status) if status.code() == Some(EXIT_WALL) => "it passed its wall time".into(),
            Ok(status) => format!("its process crashed ({status})"),
            Err(err) => format!("its process stopped answering ({err})"),
        }
    }

    /// Kills the child and reaps it. A browser client's child first has its stdin closed and
    /// its grace to exit by itself, stopping what it started; then its whole process group is
    /// killed, so no browser, gateway or service outlives it (#1044 review C1).
    pub fn kill(&mut self) {
        if let Some(grace) = self.group_grace {
            // Closing stdin tells the child to stop.
            self.stdin = None;
            let by = Instant::now() + grace;
            while Instant::now() < by && matches!(self.process.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            #[cfg(unix)]
            {
                // The group's id is the child's pid; the group lives on after the child exits.
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", self.process.id())])
                    .stderr(Stdio::null())
                    .status();
            }
        }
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

impl Drop for Child {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The longest line a child may write: anything longer stops it (L6).
pub const MAX_LINE_BYTES: usize = 4 << 20;

/// How many record lines a child may still write, and how long each may be (L6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordLimits {
    pub max_line_bytes: usize,
    pub lines_left: usize,
}

impl RecordLimits {
    fn take(&mut self, bytes: usize) -> Result<(), String> {
        if bytes > self.max_line_bytes {
            return Err(format!(
                "it wrote a record line of {bytes} bytes, over {}",
                self.max_line_bytes
            ));
        }
        if self.lines_left == 0 {
            return Err("it wrote more record lines than a child may".into());
        }
        self.lines_left -= 1;
        Ok(())
    }
}

/// A child's record line's record; `None` for a line that is not one.
pub(crate) fn record_line(line: &str) -> Option<Value> {
    let mut value = serde_json::from_str::<Value>(line).ok()?;
    value.as_object_mut()?.remove("record")
}

/// A child's answer line, parsed; `None` for a line that is not one.
fn answer_line(line: &str) -> Option<Value> {
    let value = serde_json::from_str::<Value>(line).ok()?;
    (value.get("error").is_some() || value.get("ok").is_some()).then_some(value)
}

/// Resident memory of process `pid` in MB, where the platform says (Linux).
pub fn resident_mb(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

/// When process `pid` started, in clock ticks since boot (Linux), so that a check on a pid is
/// never fooled by another process that reused it.
pub fn start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name can hold spaces and parentheses: the fields after it follow the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Whether the process that was `pid` and started at `started` still runs: not gone, not a
/// zombie, and not another process that took the pid.
pub fn still_running(pid: u32, started: u64) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some(close) = stat.rfind(')') else {
        return false;
    };
    let mut fields = stat[close + 1..].split_whitespace();
    let state = fields.next();
    let start = fields.nth(18).and_then(|s| s.parse::<u64>().ok());
    state != Some("Z") && start == Some(started)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ok_and_error_lines_are_answers() {
        assert!(answer_line(r#"{"ok": 1}"#).is_some());
        assert!(answer_line(r#"{"error": {"code": "failed"}}"#).is_some());
        assert!(answer_line(r#"{"other": 1}"#).is_none());
        assert!(answer_line("hello from a game").is_none());
        assert_eq!(
            record_line(r#"{"record": {"a": 1}}"#),
            Some(json!({ "a": 1 }))
        );
        assert!(record_line(r#"{"ok": 1}"#).is_none());
    }

    #[test]
    fn record_lines_are_bounded_in_size_and_count() {
        let mut limits = RecordLimits {
            max_line_bytes: 10,
            lines_left: 2,
        };
        assert!(limits.take(11).is_err());
        assert!(limits.take(10).is_ok());
        assert!(limits.take(1).is_ok());
        assert!(limits.take(1).is_err());
    }

    /// A grandchild's pid, from the file the shell wrote, and when it started.
    #[cfg(target_os = "linux")]
    fn grandchild(file: &Path) -> (u32, u64) {
        let by = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(pid) = std::fs::read_to_string(file)
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok())
                && let Some(started) = start_time(pid)
            {
                return (pid, started);
            }
            assert!(Instant::now() < by, "the shell wrote no pid");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// #1044 review C1: a browser client's child is given its stdin's close to stop what it
    /// started, and whatever it leaves running in its group is killed with it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_web_child_stops_on_stdin_and_its_group_dies_with_it() {
        let dir = std::env::temp_dir().join(format!("euc-group-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let start = |script: &str, grace: Duration| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            Child::start_group(command, Path::new("sh"), grace).unwrap()
        };

        // A child that stops its own grandchild when stdin closes: it exits within the grace.
        let tidy = dir.join("tidy");
        let mut child = start(
            &format!(
                "sleep 300 & echo $! > {}; cat > /dev/null; kill $!; echo bye > {}.done",
                tidy.display(),
                tidy.display()
            ),
            Duration::from_secs(20),
        );
        let (pid, started) = grandchild(&tidy);
        let at = Instant::now();
        child.kill();
        assert!(at.elapsed() < Duration::from_secs(10), "{:?}", at.elapsed());
        assert!(
            dir.join("tidy.done").exists(),
            "the child ran its own shutdown"
        );
        assert!(!still_running(pid, started));

        // A child that ignores stdin: its grace runs out and the group is killed, grandchild
        // and all.
        let stuck = dir.join("stuck");
        let mut child = start(
            &format!(
                "sleep 300 & echo $! > {}; while :; do sleep 1; done",
                stuck.display()
            ),
            Duration::from_millis(300),
        );
        let (pid, started) = grandchild(&stuck);
        child.kill();
        let by = Instant::now() + Duration::from_secs(5);
        while still_running(pid, started) && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !still_running(pid, started),
            "the grandchild outlived the group kill"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_process_is_still_running_and_a_wrong_start_is_not() {
        let pid = std::process::id();
        let started = start_time(pid).expect("a start time");
        assert!(still_running(pid, started));
        assert!(!still_running(pid, started + 1));
    }
}
