//! The one WebTransport gateway every browser client of a UDP session goes through (VER-34,
//! #1044 review C6), started by the host once the server has its port, so the gateway's shared
//! load and its per-address limits are those of a real deployment with several players behind
//! one address.
//!
//! It runs `euc-webtransport-gw` on 127.0.0.1 with a development certificate made in memory,
//! relaying from [`crate::udp::GATEWAY_SOURCE`] (the one source the server trusts) for the
//! browser clients' page origins only, and reads the certificate's hash and its address from
//! what it prints. Stopping it (SIGINT) makes it print its counters, which the soak reports and
//! judges.

// The gateway is a process on the wall clock, outside any simulation: its start and stop
// limits read wall time.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The gateway's path.
pub const GATEWAY_PATH: &str = "/play";
/// How long the gateway may take to say where it listens.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long it may take to stop and print its counters.
const STOP_LIMIT: Duration = Duration::from_secs(10);
/// The line the gateway prints its counters on as it stops.
pub const STATS_PREFIX: &str = "euc-webtransport-gw stats: ";

/// The gateway's counters as it stopped (`None` when it printed none), and everything it
/// printed.
pub type Stopped = (Option<BTreeMap<String, u64>>, Vec<String>);

/// A running gateway. Dropping it kills it.
pub struct Gateway {
    process: Child,
    lines: Arc<Mutex<Vec<String>>>,
    /// `https://127.0.0.1:<port>/play`.
    pub url: String,
    /// The development certificate's SHA-256, as the gateway prints it, for the page to pin.
    pub hash: String,
}

impl Gateway {
    /// Starts the gateway in front of the server on `server_port`, for pages from `origins`.
    pub fn start(exe: &Path, server_port: u16, origins: &[String]) -> Result<Self, String> {
        let mut command = Command::new(exe);
        command
            .args(["--bind", "127.0.0.1:0"])
            .args(["--server", &format!("127.0.0.1:{server_port}")])
            .args(["--relay-source", &crate::udp::GATEWAY_SOURCE.to_string()])
            .args(["--path", GATEWAY_PATH])
            .args(["--dev-cert", "localhost", "--dev-cert", "127.0.0.1"]);
        for origin in origins {
            command.args(["--origin", origin]);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut process = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start the gateway {}: {e}", exe.display()))?;
        let lines = Arc::new(Mutex::new(Vec::new()));
        for stream in [
            process
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
            process
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let lines = Arc::clone(&lines);
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if let Ok(mut lines) = lines.lock() {
                        lines.push(line);
                    }
                }
            });
        }
        let mut gateway = Self {
            process,
            lines,
            url: String::new(),
            hash: String::new(),
        };
        gateway.hash = gateway.wait_for("pin sha-256 ")?;
        let listening = gateway.wait_for("listening on ")?;
        let addr = listening
            .split_whitespace()
            .next()
            .ok_or("the gateway named no address")?;
        gateway.url = format!("https://{addr}{GATEWAY_PATH}");
        Ok(gateway)
    }

    /// Every line the gateway has printed so far.
    pub fn log(&self) -> Vec<String> {
        self.lines.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// The rest of the first line holding `marker`.
    fn wait_for(&mut self, marker: &str) -> Result<String, String> {
        let by = Instant::now() + START_LIMIT;
        loop {
            if let Some(rest) = self.log().iter().find_map(|l| {
                l.find(marker)
                    .map(|at| l[at + marker.len()..].trim().to_string())
            }) {
                return Ok(rest);
            }
            if let Ok(Some(status)) = self.process.try_wait() {
                return Err(format!(
                    "the gateway exited ({status}) before saying {marker:?}: {}",
                    self.log().join(" | ")
                ));
            }
            if Instant::now() > by {
                return Err(format!(
                    "the gateway did not say {marker:?} within {} s",
                    START_LIMIT.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Stops the gateway and returns its counters, from the line it prints as it stops.
    pub fn stop(&mut self) -> Option<BTreeMap<String, u64>> {
        if matches!(self.process.try_wait(), Ok(None)) {
            #[cfg(unix)]
            let _ = Command::new("kill")
                .args(["-INT", &self.process.id().to_string()])
                .status();
            let by = Instant::now() + STOP_LIMIT;
            while Instant::now() < by && matches!(self.process.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        self.kill();
        // The readers finish once the pipes close.
        std::thread::sleep(Duration::from_millis(50));
        self.log().iter().rev().find_map(|l| counters(l))
    }

    fn kill(&mut self) {
        #[cfg(unix)]
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", self.process.id())])
            .stderr(Stdio::null())
            .status();
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The counters on a gateway's stats line: `key=value` pairs after [`STATS_PREFIX`].
pub fn counters(line: &str) -> Option<BTreeMap<String, u64>> {
    let rest = &line[line.find(STATS_PREFIX)? + STATS_PREFIX.len()..];
    Some(
        rest.split_whitespace()
            .filter_map(|pair| {
                let (key, value) = pair.split_once('=')?;
                Some((key.to_string(), value.parse().ok()?))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stats_line_reads_as_counters() {
        let line = "stderr: euc-webtransport-gw stats: sessions_opened=2 datagrams_dropped=0 datagrams_up=9";
        let c = counters(line).unwrap();
        assert_eq!(c["sessions_opened"], 2);
        assert_eq!(c["datagrams_dropped"], 0);
        assert_eq!(c.len(), 3);
        assert_eq!(counters("listening on 127.0.0.1:1"), None);
    }
}
