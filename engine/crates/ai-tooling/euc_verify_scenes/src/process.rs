//! The one launcher of `eucalyptus-session` children (MCP-23, C4 as amended by the PR 2
//! layering addendum, L3): `euc_engine_mcp`'s process sessions, its UDP sessions and the net
//! soak all start their children here, and nothing else in those crates builds a
//! [`std::process::Command`] for a session child.
//!
//! - **What a caller can choose.** Only the [`Launcher`] (the binary, the project root and the
//!   worker count, which each host builds from its own configuration, never from tool input),
//!   the game plugin library a process session loads, and the memory limit. A caller cannot add
//!   arguments or environment, and a [`Child`] is only ever the process it started.
//! - **The protocol.** One JSON line in for each call, one answer line out: `{"ok": ...}` or
//!   `{"error": ...}`. Any other line a child prints, such as a game's `println!`, goes to the
//!   host's stderr.
//! - **Limits and cleanup.** [`Child::receive`] stops a child past its deadline or its memory
//!   limit. [`Child::kill`] kills and reaps; a child whose stdin closes exits by itself, so none
//!   outlives a killed host.

// Process control waits on wall time (deadlines, the open budget), never simulation time; the
// scene in `soak` stays under the lint.
#![allow(clippy::disallowed_methods)]
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The exit code of a session child that went over its memory limit.
pub const EXIT_MEMORY: i32 = 3;
/// The exit code of a UDP session child whose session's wall time ran out.
pub const EXIT_WALL: i32 = 4;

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

/// One `eucalyptus-session` child. Dropping it kills and reaps it (#446 review F3). A caller
/// can only start it, ask it calls and kill it: what it is sent is this crate's to write, so no
/// caller can write a networked session's first line itself (F2).
pub struct Child {
    process: std::process::Child,
    stdin: ChildStdin,
    /// The child's stdout, a line at a time; disconnected when the child exits.
    lines: Receiver<String>,
}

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
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| {
                format!(
                    "could not start {} for a process session: {err}",
                    launcher.exe.display()
                )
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

    /// Waits for the child's answer line to the line sent last, stopping the child past
    /// `deadline` or `memory_mb`.
    pub(crate) fn receive(&mut self, deadline: Instant, memory_mb: u64) -> Result<Value, String> {
        loop {
            match self.lines.recv_timeout(Duration::from_millis(100)) {
                // Anything else on stdout, such as a game's `println!`, is passed to stderr.
                Ok(line) => match answer_line(&line) {
                    Some(answer) => return Ok(answer),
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
            Ok(status) if status.code() == Some(EXIT_WALL) => "it passed its wall time".into(),
            Ok(status) => format!("its process crashed ({status})"),
            Err(err) => format!("its process stopped answering ({err})"),
        }
    }

    /// Kills the child and reaps it.
    pub fn kill(&mut self) {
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
