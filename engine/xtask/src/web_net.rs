//! `xtask web-net` (KERN-45): a browser client joins a dedicated server through the WebTransport
//! gateway, in headless Chromium, over real sockets on loopback.
//!
//! The run:
//! 1. builds the page fixture (`xtask/fixtures/web_net`) for wasm32 in release with debug
//!    assertions (so the page's certificate hash is honoured), and the fixture server
//!    (`web_net_server`) and the gateway natively;
//! 2. starts the server on 127.0.0.1 trusting the relay source 127.0.0.13; it draws its key from
//!    the OS and mints one connect token, which it hands over on its stdout;
//! 3. starts the gateway with a development certificate for `localhost` and `127.0.0.1`, relaying
//!    from 127.0.0.13 to the server, for the page's origin only, and reads the certificate's
//!    SHA-256 it prints;
//! 4. writes the page's gateway metas, serves the folder on loopback and opens it in headless
//!    Chromium with the token in the URL fragment, which the static server never receives. The
//!    token goes on no command line and into no served file or log; the key never leaves the
//!    server. Chromium gets no certificate-bypass or QUIC-forcing switch: the page pins by hash.
//!
//! It passes when the page logs `connected` and `synced` within 30 s and then `closed`; the
//! server saw exactly one connection, from the page's loopback address relayed from 127.0.0.13;
//! the server's `relay_malformed`, `relay_peer_changed` and `relay_untrusted` are 0; the gateway
//! dropped no datagram; and the page logged no error. Its last line gives the session's
//! `maxDatagramSize` beside the server's `net.mtu_floor` (`reviews/ver34-scope-ruling.md` F5).
//! Every child is killed on exit and on failure; Ctrl-C reaches them through the terminal's
//! process group.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::web::{console_lines, evaluate, listen, page_errors};

pub const USAGE: &str = "cargo run -p xtask -- web-net [--out <dir>] [--allow-missing chromium] [--cluster]   (a browser client through the WebTransport gateway, KERN-45; --cluster: through a fleet server's gateway on the local kind cluster, TRAN-43)";

/// The page fixture's manifest, from the engine folder.
pub const FIXTURE_NET: &str = "xtask/fixtures/web_net/Cargo.toml";
/// The gateway's relay source, which the server trusts.
pub const RELAY_SOURCE: &str = "127.0.0.13";
/// The gateway's path.
const GATEWAY_PATH: &str = "/play";
/// How long the page may take to log `connected` and `synced`.
pub const CONNECT_LIMIT: Duration = Duration::from_secs(30);
/// How long, after that, it may take to log `closed` (it holds the connection for 10 s).
pub const CLOSE_LIMIT: Duration = Duration::from_secs(25);
/// How long a child may take to say where it listens.
const START_LIMIT: Duration = Duration::from_secs(30);
/// Switches that would let the browser skip the certificate check or force QUIC: none may be
/// on the launch.
pub const FORBIDDEN_SWITCHES: &[&str] = &[
    "--ignore-certificate-errors",
    "--origin-to-force-quic-on",
    "--webtransport-developer-mode",
];

pub const OPEN_LINE: &str = "euc: net open max_datagram=";
pub const CONNECTED_LINE: &str = "euc: net connected";
pub const SYNCED_LINE: &str = "euc: net synced rtt_ms=";
pub const CLOSED_LINE: &str = "euc: net closed";
pub const FAILED_LINE: &str = "euc: net failed";
/// The server's token line, which is never written to a log.
const TOKEN_LINE: &str = "web-net-server token ";

/// `web-net`'s arguments.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    /// The output folder (default `<target>/web-net`, or `<target>/web-net-cluster`).
    pub out: PathBuf,
    /// Whether a missing browser toolchain skips the run.
    pub allow_missing: bool,
    /// The cluster mode (TRAN-43, `web_net_cluster`).
    pub cluster: bool,
}

/// Reads `web-net`'s arguments.
pub fn parse(args: &[String], target: &Path) -> Result<Parsed, String> {
    let mut out = None;
    let mut allow_missing = false;
    let mut cluster = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().ok_or("--out needs a folder")?)),
            "--cluster" => cluster = true,
            "--allow-missing" => match args.next().map(String::as_str) {
                Some("chromium") => allow_missing = true,
                other => {
                    return Err(format!(
                        "--allow-missing takes chromium, not {other:?}\n{USAGE}"
                    ))
                }
            },
            other => return Err(format!("web-net: unknown argument {other}\n{USAGE}")),
        }
    }
    // A cluster run fails, never passes, without what it needs (review C5).
    if cluster && allow_missing {
        return Err(format!(
            "web-net: --cluster cannot be skipped: it takes no --allow-missing\n{USAGE}"
        ));
    }
    let out = out.unwrap_or_else(|| {
        target.join(if cluster {
            "web-net-cluster"
        } else {
            "web-net"
        })
    });
    Ok(Parsed {
        out,
        allow_missing,
        cluster,
    })
}

/// A child process killed when dropped, with its stdout lines arriving on a channel.
pub(crate) struct Proc {
    name: &'static str,
    child: Child,
    lines: Receiver<String>,
    /// Every line read so far, the token line redacted.
    pub(crate) log: Vec<String>,
    /// The same lines unredacted, kept in memory only.
    raw: Vec<String>,
}

impl Proc {
    /// Starts `command`; its stdin is a pipe this holds, closed by [`Self::close_stdin`].
    pub(crate) fn start(name: &'static str, mut command: Command) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {name}: {e}"))?;
        let (send, lines) = mpsc::channel();
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let err_send = send.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    return;
                }
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if err_send.send(format!("stderr: {line}")).is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            name,
            child,
            lines,
            log: Vec::new(),
            raw: Vec::new(),
        })
    }

    /// Takes the lines that have arrived.
    pub(crate) fn drain(&mut self) {
        while let Ok(line) = self.lines.try_recv() {
            self.log.push(redact(&line));
            self.raw.push(line);
        }
    }

    /// Waits for the first line starting with `prefix` and returns the rest of it.
    pub(crate) fn wait_for(&mut self, prefix: &str, limit: Duration) -> Result<String, String> {
        let started = Instant::now();
        loop {
            self.drain();
            for line in &self.raw {
                if let Some(rest) = line.find(prefix).map(|at| &line[at + prefix.len()..]) {
                    return Ok(rest.trim().to_string());
                }
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!(
                    "{} exited ({status}) before saying {prefix:?}:\n  {}",
                    self.name,
                    self.log.join("\n  ")
                ));
            }
            if started.elapsed() > limit {
                return Err(format!(
                    "{} did not say {prefix:?} within {} s",
                    self.name,
                    limit.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// SIGINT on unix (the gateway prints its counters then), a kill elsewhere; then waits up
    /// to `limit` for it to exit and reads its last lines.
    pub(crate) fn stop(&mut self, limit: Duration) {
        if self.child.try_wait().ok().flatten().is_none() {
            #[cfg(unix)]
            let _ = Command::new("kill")
                .args(["-INT", &self.child.id().to_string()])
                .status();
            #[cfg(not(unix))]
            let _ = self.child.kill();
        }
        self.wait_exit(limit, true);
    }

    /// Closes the child's stdin: the fixture server stops on it.
    pub(crate) fn close_stdin(&mut self) {
        drop(self.child.stdin.take());
    }

    /// Waits up to `limit` for the child to exit; with `kill`, kills it after.
    pub(crate) fn wait_exit(&mut self, limit: Duration, kill: bool) {
        let started = Instant::now();
        while self.child.try_wait().ok().flatten().is_none() && started.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !kill && self.child.try_wait().ok().flatten().is_none() {
            self.drain();
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The reader threads end with the pipes; give them a moment.
        std::thread::sleep(Duration::from_millis(100));
        self.drain();
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A server line with its token replaced, as every log keeps it.
pub fn redact(line: &str) -> String {
    match line.find(TOKEN_LINE) {
        Some(at) => format!("{}{TOKEN_LINE}<redacted>", &line[..at]),
        None => line.to_string(),
    }
}

/// `name=value` pairs from a counters line.
pub fn counters(line: &str) -> BTreeMap<String, u64> {
    line.split_whitespace()
        .filter_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            Some((name.to_string(), value.parse().ok()?))
        })
        .collect()
}

/// What a passing run measured.
#[derive(Debug)]
pub struct NetRun {
    pub max_datagram: u64,
    pub mtu_floor: u64,
    pub rtt_ms: u64,
    pub connect_ms: u128,
}

impl NetRun {
    /// The run's last line.
    pub fn last_line(&self) -> String {
        let fits = if self.max_datagram >= self.mtu_floor {
            "fits"
        } else {
            "is BELOW the floor: a transport WP is needed (reviews/ver34-scope-ruling.md F5)"
        };
        format!(
            "web net ok: max_datagram={} mtu_floor={} ({fits}), rtt_ms={}, connected and synced in {} ms",
            self.max_datagram, self.mtu_floor, self.rtt_ms, self.connect_ms
        )
    }
}

/// The verdicts on a finished run's lines. `Err` lists every failure.
pub fn judge(
    page: &[String],
    page_errors: &[String],
    server: &[String],
    gateway: &[String],
    page_addr_ip: &str,
) -> Result<(u64, u64, u64), String> {
    let mut problems = Vec::new();
    let find = |prefix: &str| {
        page.iter()
            .find_map(|l| l.strip_prefix(prefix).map(str::trim))
    };
    for (what, line) in [
        ("open", OPEN_LINE),
        ("connected", CONNECTED_LINE),
        ("synced", SYNCED_LINE),
        ("closed", CLOSED_LINE),
    ] {
        if find(line).is_none() {
            problems.push(format!("the page did not log {what} ({line:?})"));
        }
    }
    if let Some(failed) = page.iter().find(|l| l.starts_with(FAILED_LINE)) {
        problems.push(format!("the page failed: {failed}"));
    }
    for error in page_errors {
        problems.push(format!("the page logged an error: {error}"));
    }
    let max_datagram = find(OPEN_LINE).and_then(|v| v.parse().ok()).unwrap_or(0);
    let rtt_ms = find(SYNCED_LINE).and_then(|v| v.parse().ok()).unwrap_or(0);
    let connections: Vec<_> = server
        .iter()
        .filter_map(|l| l.strip_prefix("web-net-server connected "))
        .collect();
    if connections.len() != 1 {
        problems.push(format!(
            "the server saw {} connections, not 1",
            connections.len()
        ));
    }
    for connection in &connections {
        let fields = fields(connection);
        let peer = fields.get("peer").map(String::as_str).unwrap_or("");
        let remote = fields.get("remote").map(String::as_str).unwrap_or("");
        let ip = |addr: &str| addr.rsplit_once(':').map(|(ip, _)| ip.to_string());
        if ip(peer).as_deref() != Some(page_addr_ip) {
            problems.push(format!(
                "the connection's player address is {peer}, not on the page's {page_addr_ip}"
            ));
        }
        if ip(remote).as_deref() != Some(RELAY_SOURCE) {
            problems.push(format!(
                "the connection's datagrams came from {remote}, not the gateway's relay source {RELAY_SOURCE}"
            ));
        }
    }
    let server_counters = server
        .iter()
        .find_map(|l| l.strip_prefix("web-net-server counters "))
        .map(counters);
    let mtu_floor = match &server_counters {
        None => {
            problems.push("the server printed no counters".into());
            0
        }
        Some(c) => {
            for name in ["relay_malformed", "relay_peer_changed", "relay_untrusted"] {
                match c.get(name) {
                    Some(0) => {}
                    Some(n) => problems.push(format!("the server counted {name}={n}")),
                    None => problems.push(format!("the server's counters lack {name}")),
                }
            }
            c.get("mtu_floor").copied().unwrap_or(0)
        }
    };
    match gateway.iter().find_map(|l| {
        l.split_once("euc-webtransport-gw stats: ")
            .map(|(_, rest)| counters(rest))
    }) {
        None => problems.push("the gateway printed no counters when it stopped".into()),
        Some(c) => {
            for name in ["datagrams_dropped", "datagrams_shed"] {
                match c.get(name) {
                    Some(0) => {}
                    Some(n) => problems.push(format!("the gateway counted {name}={n}")),
                    None => problems.push(format!("the gateway's counters lack {name}")),
                }
            }
            if c.get("sessions_opened") != Some(&1) {
                problems.push(format!(
                    "the gateway opened {:?} sessions, not 1",
                    c.get("sessions_opened")
                ));
            }
        }
    }
    if problems.is_empty() {
        Ok((max_datagram, mtu_floor, rtt_ms))
    } else {
        Err(problems.join("\n  "))
    }
}

fn fields(text: &str) -> BTreeMap<String, String> {
    text.split_whitespace()
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// Fails when `secret` appears in any file under `dir`.
pub fn check_not_in(dir: &Path, secret: &str) -> Result<(), String> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = fs::read(&path)
                && bytes.windows(secret.len()).any(|w| w == secret.as_bytes())
            {
                return Err(format!("{} holds the connect token", path.display()));
            }
        }
    }
    Ok(())
}

fn cargo_build(engine: &Path, packages: &[&str]) -> Result<(), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.args(["build", "-q"]).current_dir(engine);
    for p in packages {
        command.args(["-p", p]);
    }
    let status = command
        .status()
        .map_err(|e| format!("could not start cargo: {e}"))?;
    if !status.success() {
        return Err(format!("web net: cargo build {packages:?} failed"));
    }
    Ok(())
}

/// Runs the whole check; `out` keeps the site, the page's console and the children's logs.
pub fn run(engine: &Path, out: &Path) -> Result<NetRun, String> {
    let target = crate::target_guard::target_dir(engine);
    let site = out.join("site");
    let args = crate::web::Args {
        manifest_path: engine.join(FIXTURE_NET),
        out: site.clone(),
        debug_assertions: true,
        ..crate::web::Args::default()
    };
    crate::web::run(engine, &args)?;
    println!("== web net: the fixture server and the gateway");
    cargo_build(engine, &["web_net_server", "euc_webtransport_gw"])?;
    let bin = |name: &str| target.join("debug").join(name);

    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("could not listen on loopback: {err}"))?;
    let page_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let origin = format!("http://127.0.0.1:{page_port}");

    let mut server_cmd = Command::new(bin("web-net-server"));
    server_cmd.args(["--gateway", RELAY_SOURCE, "--seconds", "120"]);
    let mut server = Proc::start("web-net-server", server_cmd)?;
    let server_addr = server.wait_for("web-net-server listening ", START_LIMIT)?;

    let mut gateway_cmd = Command::new(bin("euc-webtransport-gw"));
    gateway_cmd
        .args(["--bind", "127.0.0.1:0", "--server", &server_addr])
        .args(["--relay-source", RELAY_SOURCE, "--path", GATEWAY_PATH])
        .args(["--dev-cert", "localhost", "--dev-cert", "127.0.0.1"])
        .args(["--origin", &origin]);
    let mut gateway = Proc::start("euc-webtransport-gw", gateway_cmd)?;
    let hash = gateway.wait_for("pin sha-256 ", START_LIMIT)?;
    let listening = gateway.wait_for("listening on ", START_LIMIT)?;
    let gateway_addr = listening
        .split_whitespace()
        .next()
        .ok_or("the gateway named no address")?
        .to_string();
    let url = format!("https://{gateway_addr}{GATEWAY_PATH}");
    println!("== web net: server {server_addr}, gateway {url} (sha-256 {hash}), page {origin}");

    let index = site.join("index.html");
    fs::write(
        &index,
        crate::web::page_with("web_net", Some((&url, std::slice::from_ref(&hash)))),
    )
    .map_err(|e| format!("{}: {e}", index.display()))?;
    // The token, read last: it is fresh for net.token_expiry_s.
    let token = server.wait_for(TOKEN_LINE, START_LIMIT)?;
    let root = site.clone();
    std::thread::spawn(move || listen(&listener, &root, false));

    let exe = crate::cdp::find_chromium().ok_or("no Chromium: set CHROME or install one")?;
    let browser = crate::cdp::Browser::launch(&exe, (640, 480), &[])?;
    if let Some(bad) = browser
        .args()
        .iter()
        .find(|a| FORBIDDEN_SWITCHES.iter().any(|f| a.starts_with(f)))
    {
        return Err(format!("web net: the browser was launched with {bad}"));
    }
    let mut page = browser.page()?;
    for domain in ["Runtime.enable", "Log.enable", "Page.enable"] {
        page.call(domain, serde_json::json!({}))?;
    }
    let started = Instant::now();
    page.call(
        "Page.navigate",
        serde_json::json!({ "url": format!("{origin}/#token={token}") }),
    )?;
    let wait = "new Promise((ok) => setTimeout(() => ok(0), 250))";
    let has = |lines: &[String], prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
    let mut connect_ms = 0;
    loop {
        server.drain();
        gateway.drain();
        let lines = console_lines(&page.events);
        if has(&lines, FAILED_LINE) || !page_errors(&page.events).is_empty() {
            break;
        }
        if connect_ms == 0 && has(&lines, CONNECTED_LINE) && has(&lines, SYNCED_LINE) {
            connect_ms = started.elapsed().as_millis();
            println!("web net: connected and synced after {connect_ms} ms");
        }
        if has(&lines, CLOSED_LINE) {
            break;
        }
        if connect_ms == 0 && started.elapsed() > CONNECT_LIMIT {
            break;
        }
        if started.elapsed() > CONNECT_LIMIT + CLOSE_LIMIT {
            break;
        }
        evaluate(&mut page, wait)?;
    }
    let lines = console_lines(&page.events);
    let errors = page_errors(&page.events);
    drop(page);
    drop(browser);
    // The server stops a second after its connection closes, or when its stdin closes; the
    // gateway on SIGINT.
    server.wait_exit(Duration::from_secs(3), false);
    server.close_stdin();
    server.wait_exit(Duration::from_secs(10), true);
    gateway.stop(Duration::from_secs(10));

    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let write = |name: &str, lines: &[String]| {
        let path = out.join(name);
        fs::write(&path, lines.join("\n") + "\n").map(|()| path)
    };
    let console = write("console.log", &lines).map_err(|e| e.to_string())?;
    write("server.log", &server.log).map_err(|e| e.to_string())?;
    write("gateway.log", &gateway.log).map_err(|e| e.to_string())?;
    check_not_in(out, &token)?;
    let (max_datagram, mtu_floor, rtt_ms) =
        judge(&lines, &errors, &server.log, &gateway.log, "127.0.0.1").map_err(|why| {
            format!(
                "web net failed:\n  {why}\n  logs: {} (console.log, server.log, gateway.log)",
                out.display()
            )
        })?;
    if connect_ms == 0 || Duration::from_millis(connect_ms as u64) > CONNECT_LIMIT {
        return Err(format!(
            "web net failed: the page did not connect and sync within {} s; console: {}",
            CONNECT_LIMIT.as_secs(),
            console.display()
        ));
    }
    Ok(NetRun {
        max_datagram,
        mtu_floor,
        rtt_ms,
        connect_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_ok() -> Vec<String> {
        [
            "euc: net open max_datagram=1232",
            "euc: net connected",
            "euc: net synced rtt_ms=3",
            "euc: net closed",
        ]
        .map(String::from)
        .to_vec()
    }

    fn server_ok() -> Vec<String> {
        [
            "web-net-server listening 127.0.0.1:40000",
            "web-net-server token <redacted>",
            "web-net-server connected peer=127.0.0.1:51000 remote=127.0.0.13:42000",
            "web-net-server disconnected",
            "web-net-server counters connections_opened=1 relay_frames=900 relay_untrusted=0 relay_malformed=0 relay_peer_changed=0 mtu_floor=1300",
        ]
        .map(String::from)
        .to_vec()
    }

    fn gateway_ok() -> Vec<String> {
        vec!["euc-webtransport-gw stats: sessions_opened=1 sessions_closed=1 datagrams_up=900 datagrams_down=900 datagrams_dropped=0 datagrams_shed=0".into()]
    }

    #[test]
    fn a_clean_run_passes_and_reports_the_datagram_size_against_the_floor() {
        let (max, floor, rtt) =
            judge(&page_ok(), &[], &server_ok(), &gateway_ok(), "127.0.0.1").unwrap();
        assert_eq!((max, floor, rtt), (1232, 1300, 3));
        let run = NetRun {
            max_datagram: max,
            mtu_floor: floor,
            rtt_ms: rtt,
            connect_ms: 900,
        };
        assert!(
            run.last_line().contains("BELOW the floor"),
            "{}",
            run.last_line()
        );
    }

    #[test]
    fn each_failure_is_named() {
        let mut page = page_ok();
        page.retain(|l| !l.starts_with(SYNCED_LINE));
        let mut server = server_ok();
        server[2] = "web-net-server connected peer=127.0.0.1:51000 remote=127.0.0.1:42000".into();
        server[4] = server[4].replace("relay_malformed=0", "relay_malformed=2");
        let gateway = vec![gateway_ok()[0].replace("datagrams_dropped=0", "datagrams_dropped=5")];
        let err = judge(
            &page,
            &["console: boom".into()],
            &server,
            &gateway,
            "127.0.0.1",
        )
        .unwrap_err();
        for want in [
            "did not log synced",
            "logged an error",
            "not the gateway's relay source",
            "relay_malformed=2",
            "datagrams_dropped=5",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        let err = judge(&page_ok(), &[], &server_ok()[..2], &[], "127.0.0.1").unwrap_err();
        assert!(err.contains("0 connections"), "{err}");
        assert!(err.contains("server printed no counters"), "{err}");
        assert!(err.contains("gateway printed no counters"), "{err}");
    }

    #[test]
    fn the_token_line_is_redacted_from_every_log() {
        assert_eq!(
            redact("web-net-server token 00ff"),
            "web-net-server token <redacted>"
        );
        assert_eq!(redact("other 00ff"), "other 00ff");
        let dir = std::env::temp_dir().join(format!("euc-web-net-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("site")).unwrap();
        fs::write(dir.join("site/index.html"), "<meta>").unwrap();
        assert!(check_not_in(&dir, "abcdef0123").is_ok());
        fs::write(dir.join("server.log"), "x abcdef0123 y").unwrap();
        assert!(check_not_in(&dir, "abcdef0123").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_launch_has_no_bypass_switch() {
        // Browser::launch's switches for this run: none forbidden.
        for switch in crate::web::PageGpu::WebGpu.switches() {
            assert!(
                !FORBIDDEN_SWITCHES.iter().any(|f| switch.starts_with(f)),
                "{switch}"
            );
        }
        let source = include_str!("cdp.rs");
        for forbidden in FORBIDDEN_SWITCHES {
            assert!(
                !source.contains(forbidden),
                "cdp.rs launches with {forbidden}"
            );
        }
    }

    #[test]
    fn the_arguments_parse() {
        let target = Path::new("/t");
        assert_eq!(
            parse(&[], target).unwrap(),
            Parsed {
                out: PathBuf::from("/t/web-net"),
                allow_missing: false,
                cluster: false
            }
        );
        let args = ["--out", "o", "--allow-missing", "chromium"].map(String::from);
        assert_eq!(
            parse(&args, target).unwrap(),
            Parsed {
                out: PathBuf::from("o"),
                allow_missing: true,
                cluster: false
            }
        );
        assert_eq!(
            parse(&["--cluster".into()], target).unwrap(),
            Parsed {
                out: PathBuf::from("/t/web-net-cluster"),
                allow_missing: false,
                cluster: true
            }
        );
        assert!(parse(&["--allow-missing".into(), "deny".into()], target).is_err());
        let both = ["--cluster", "--allow-missing", "chromium"].map(String::from);
        assert!(parse(&both, target)
            .unwrap_err()
            .contains("--cluster cannot be skipped"));
    }
}
