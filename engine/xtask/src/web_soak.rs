//! The browser client of a mixed net soak (VER-34): `xtask soak net --web-clients <n>` builds the
//! page (`xtask/fixtures/web_soak`), the gateway and the online services, and the soak host
//! starts one `xtask web-soak-child` per browser client in place of an `eucalyptus-session`
//! child.
//!
//! The host starts one WebTransport gateway for every browser client once the server has its
//! port (`euc_verify_scenes::gateway`, #1044 review C6), and tells each child the port to serve
//! its page on (an origin the gateway allows), the gateway's address and its certificate hash.
//!
//! A child speaks the same lines as a native client's child (`euc_verify_scenes::udp`). Its
//! first stdin line is the client's `net_udp` start line, carrying the connect token the host
//! minted for this client alone, never the session key. The child then:
//! 1. starts `online-accounts` for its page (ONLN-26) and mints the page's dev sign-in token;
//! 2. copies the page into its own folder, writes the gateway metas, serves it on its port and
//!    opens it in headless Chromium, first from a second port the services do not list (the
//!    CORS check), then from its own with the start line in the URL fragment, which the static
//!    server never receives. No certificate-bypass or QUIC-forcing switch is on the launch;
//! 3. answers with the page's first line (`globalThis.eucSoakFirst`) once the client is built,
//!    then relays each call line to `globalThis.eucSoakCall` and prints what it returns: the
//!    record lines, then the answer line.
//!
//! It exits when its stdin closes, killing the browser and stopping the services, whose lines
//! and the page's console go to its stderr, which the host passes through.

use std::fs;
use std::io::{BufRead, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::web::{console_lines, evaluate, listen, page_errors};
use crate::web_net::{Proc, FORBIDDEN_SWITCHES};

pub const USAGE: &str = "cargo run -p xtask -- web-soak-child --site <dir> --page-port <port> --gateway-url <url> --gateway-hash <hex> [--chromium <exe>] [--online <exe>] [--transcript <file>]   (started by the net soak's host, VER-34)";

/// The page fixture's manifest, from the engine folder.
pub const FIXTURE_SOAK: &str = "xtask/fixtures/web_soak/Cargo.toml";
/// The page steps the client from a timer in a headless tab, which Chromium must not slow.
pub const NO_THROTTLING: &[&str] = &[
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows",
];
/// How long the services may take to say where they listen.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long the page may take to open its session and build the client.
const OPEN_LIMIT: Duration = Duration::from_secs(60);
/// How long the sign-in from the unlisted origin may take to settle.
const SIGNIN_LIMIT: Duration = Duration::from_secs(30);
/// How long the page's dev sign-in token lives.
const SIGNIN_TOKEN_S: u64 = 600;

/// What the child is told on its command line, by the host's own build.
#[derive(Debug, PartialEq)]
pub struct ChildArgs {
    pub site: PathBuf,
    /// The port to serve the page on: an origin the shared gateway allows.
    pub page_port: u16,
    /// The shared gateway's URL and certificate hash.
    pub gateway_url: String,
    pub gateway_hash: String,
    pub chromium: Option<PathBuf>,
    /// `online-accounts` (a `tools` build), for the ONLN-26 sign-in.
    pub online: Option<PathBuf>,
    /// Where to write the transcript the host checks for the session key.
    pub transcript: Option<PathBuf>,
}

pub fn parse(args: &[String]) -> Result<ChildArgs, String> {
    let (mut site, mut chromium) = (None, None);
    let (mut online, mut transcript) = (None, None);
    let (mut page_port, mut gateway_url, mut gateway_hash) = (None, None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .map(PathBuf::from)
                .ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--site" => site = Some(value()?),
            "--page-port" => {
                page_port = Some(
                    value()?
                        .to_str()
                        .and_then(|p| p.parse::<u16>().ok())
                        .filter(|&p| p != 0)
                        .ok_or_else(|| format!("--page-port takes a port\n{USAGE}"))?,
                )
            }
            "--gateway-url" => gateway_url = Some(value()?.display().to_string()),
            "--gateway-hash" => gateway_hash = Some(value()?.display().to_string()),
            "--chromium" => chromium = Some(value()?),
            "--online" => online = Some(value()?),
            "--transcript" => transcript = Some(value()?),
            // The host's memory limit holds this process, not the browser: read and unused.
            "--memory-mb" => drop(value()?),
            other => return Err(format!("web-soak-child: unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(ChildArgs {
        site: site.ok_or_else(|| format!("--site is needed\n{USAGE}"))?,
        page_port: page_port.ok_or_else(|| format!("--page-port is needed\n{USAGE}"))?,
        gateway_url: gateway_url.ok_or_else(|| format!("--gateway-url is needed\n{USAGE}"))?,
        gateway_hash: gateway_hash.ok_or_else(|| format!("--gateway-hash is needed\n{USAGE}"))?,
        chromium,
        online,
        transcript,
    })
}

/// The launcher arguments the host passes to every browser client's child; the host adds the
/// gateway's and the page's own.
pub fn launcher_args(site: &Path, chromium: &Path, online: &Path) -> Vec<String> {
    vec![
        "web-soak-child".into(),
        "--site".into(),
        site.display().to_string(),
        "--chromium".into(),
        chromium.display().to_string(),
        "--online".into(),
        online.display().to_string(),
    ]
}

/// The client index and the server's port in a start line, which the page itself checks.
fn start_fields(line: &Value) -> Result<(u64, u16), String> {
    let start = &line["net_udp"];
    let index = start["client"]
        .as_u64()
        .ok_or("the start line names no client")?;
    let port = start["server_port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p != 0)
        .ok_or("the start line names no server port")?;
    if start.get("key").is_some() || start.get("token").is_none() {
        return Err("a browser client's start line carries its token and no key".into());
    }
    Ok((index, port))
}

/// An answer line refusing the start, as a native child's would.
fn refuse(why: &str) -> String {
    json!({ "error": { "code": "failed", "message": format!("the browser client did not start: {why}") } })
        .to_string()
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &dest)?;
        } else {
            fs::copy(&path, &dest).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// The page's console and errors so far, to stderr, from `seen` on.
fn report(events: &[Value], seen: &mut usize, index: u64, transcript: &mut Transcript) {
    let mut lines = console_lines(events);
    lines.extend(page_errors(events));
    for line in lines.iter().skip(*seen) {
        let line = redact(line);
        eprintln!("web client {index}: {line}");
        transcript.note("console", &line);
    }
    *seen = lines.len();
}

/// What the child gave the page and what the page and its servers printed, appended and
/// flushed as it happens, so a host that kills the child still reads all of it (VER-34's key
/// check).
struct Transcript(Option<fs::File>);

impl Transcript {
    fn open(path: Option<&Path>) -> Self {
        Self(path.and_then(|p| {
            if let Some(dir) = p.parent() {
                let _ = fs::create_dir_all(dir);
            }
            fs::File::create(p).ok()
        }))
    }

    fn note(&mut self, what: &str, text: &str) {
        if let Some(file) = &mut self.0 {
            let _ = writeln!(file, "{what}: {text}").and_then(|()| file.flush());
        }
    }
}

/// `online-accounts` on loopback for this page (ONLN-26): dev sign-in with a key made for this
/// run, browser calls allowed from `origin` alone. Its folder holds the dev key and the session
/// key files, never under the served site.
struct Online {
    proc: Proc,
    port: u16,
    dir: PathBuf,
    /// The dev sign-in token for this page, as hex.
    token_hex: String,
}

fn start_online(exe: &Path, index: u64, origin: &str) -> Result<Online, String> {
    let dir = std::env::temp_dir().join(format!(
        "euc-web-soak-online-{index}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let key = |name: &str| {
        // 32 random bytes in a file only this user can read: the dev key's format, and the
        // session keys' too.
        let path = dir.join(name);
        euc_online::dev::DevKey::create(&path)
            .map(|key| (key, path))
            .map_err(|e| format!("{name}: {e}"))
    };
    let (dev_key, dev_path) = key("dev.key")?;
    let (_, token_path) = key("token.key")?;
    let (_, join_path) = key("join.key")?;
    let settings = dir.join("online-services.ron");
    fs::write(&settings, online_settings(origin))
        .map_err(|e| format!("{}: {e}", settings.display()))?;
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let token = euc_online::dev::sign_in_token(
        &dev_key,
        &format!("web-soak-{index}"),
        now_s + SIGNIN_TOKEN_S,
    )
    .map_err(|e| format!("the dev sign-in token: {e}"))?;
    let mut command = Command::new(exe);
    command
        .args([
            "--listen",
            "127.0.0.1:0",
            "--health",
            "127.0.0.1:0",
            "--dev-auth",
        ])
        .arg("--dev-key")
        .arg(&dev_path)
        .arg("--token-key-file")
        .arg(&token_path)
        .arg("--join-key-file")
        .arg(&join_path)
        .arg("--settings")
        .arg(&settings);
    let mut proc = Proc::start("online-accounts", command)?;
    let listening = proc.wait_for("listening on ", START_LIMIT)?;
    let port = listening
        .split(',')
        .next()
        .and_then(|a| a.trim().parse::<SocketAddr>().ok())
        .map(|a| a.port())
        .ok_or_else(|| format!("online-accounts named no address: {listening}"))?;
    let token_hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
    let _ = SIGNIN_TOKEN.set(token_hex.clone());
    Ok(Online {
        proc,
        port,
        dir,
        token_hex,
    })
}

/// This child's dev sign-in token, once made: printed lines name it as [`REDACTED`] (the #1046
/// review's note: Chromium's CORS error quotes the page's URL, fragment and all, into the step
/// log).
static SIGNIN_TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
const REDACTED: &str = "<sign-in token>";

/// `line` with the sign-in token, if any, taken out.
fn redact(line: &str) -> String {
    match SIGNIN_TOKEN.get() {
        Some(token) if !token.is_empty() => line.replace(token.as_str(), REDACTED),
        _ => line.to_string(),
    }
}

/// The services' saved values for this run: browser calls from the page's origin only.
fn online_settings(origin: &str) -> String {
    // euc_reflect's values format: a text value is a plain string.
    format!("{{\n    \"online.web_origins\": {origin:?},\n}}\n")
}

/// Polls `globalThis.eucSignIn` until the page sets it, or `limit` passes.
fn signin_outcome(page: &mut crate::cdp::Page, limit: Duration) -> Result<Value, String> {
    let began = Instant::now();
    loop {
        let value = evaluate(page, "globalThis.eucSignIn ?? null")?;
        if let Some(text) = value.as_str() {
            return Ok(serde_json::from_str(text).unwrap_or(Value::Null));
        }
        if began.elapsed() > limit {
            return Ok(
                json!({ "ok": false, "error": format!("no outcome within {} s", limit.as_secs()) }),
            );
        }
        evaluate(page, "new Promise((ok) => setTimeout(() => ok(0), 100))")?;
    }
}

/// `xtask web-soak-child`: serves one browser client until stdin closes.
pub fn child(args: &ChildArgs) -> Result<(), String> {
    // Stdin on a thread: a closed stdin ends the child at once.
    let (lines_in, lines) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if lines_in.send(line).is_err() {
                break;
            }
        }
    });
    let mut stdout = std::io::stdout();
    let mut answer = |line: &str| -> Result<(), String> {
        writeln!(stdout, "{line}")
            .and_then(|()| stdout.flush())
            .map_err(|e| e.to_string())
    };
    let mut transcript = Transcript::open(args.transcript.as_deref());
    let first = lines
        .recv()
        .map_err(|_| "stdin closed before the start line")?;
    transcript.note("start line", &first);
    let start: Value = serde_json::from_str(&first).unwrap_or_default();
    // The server's port is the gateway's business: the host started it.
    let (index, _server_port) = match start_fields(&start) {
        Ok(fields) => fields,
        Err(why) => {
            answer(&refuse(&why))?;
            return Err(why);
        }
    };

    let page_port = args.page_port;
    let listener = match TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, page_port))) {
        Ok(listener) => listener,
        Err(err) => {
            let why = format!("could not serve the page on port {page_port}: {err}");
            answer(&refuse(&why))?;
            return Err(why);
        }
    };
    let origin = format!("http://127.0.0.1:{page_port}");
    // A second origin the services do not list, for the CORS refusal.
    let other = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("could not listen on loopback: {err}"))?;
    let other_origin = format!(
        "http://127.0.0.1:{}",
        other.local_addr().map_err(|e| e.to_string())?.port()
    );
    let opened = (|| -> Result<_, String> {
        let online = match &args.online {
            Some(exe) => Some(start_online(exe, index, &origin)?),
            None => None,
        };
        let (url, hash) = (&args.gateway_url, &args.gateway_hash);
        let site = args
            .site
            .with_file_name(format!("web-soak-client-{index}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&site);
        copy_dir(&args.site, &site)?;
        let page_html = site.join("index.html");
        fs::write(
            &page_html,
            crate::web::page_with("web_soak", Some((url, std::slice::from_ref(hash)))),
        )
        .map_err(|e| format!("{}: {e}", page_html.display()))?;
        if let Ok(html) = fs::read_to_string(&page_html) {
            transcript.note("page", &html);
        }
        let root = site.clone();
        std::thread::spawn(move || listen(&listener, &root, false));
        let root = site.clone();
        std::thread::spawn(move || listen(&other, &root, false));
        let exe = args
            .chromium
            .clone()
            .or_else(crate::cdp::find_chromium)
            .ok_or("no Chromium: set CHROME or install one")?;
        let browser = crate::cdp::Browser::launch(&exe, (320, 240), NO_THROTTLING)?;
        if let Some(bad) = browser
            .args()
            .iter()
            .find(|a| FORBIDDEN_SWITCHES.iter().any(|f| a.starts_with(f)))
        {
            return Err(format!("the browser was launched with {bad}"));
        }
        let mut page = browser.page()?;
        for domain in ["Runtime.enable", "Log.enable", "Page.enable"] {
            page.call(domain, json!({}))?;
        }
        // A player's tab is in front and focused, so its animation frames, which the page
        // reports, are a foreground tab's.
        page.call("Page.bringToFront", json!({}))?;
        page.call(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
        )?;
        let fragment: String = first.bytes().map(|b| format!("{b:02x}")).collect();
        let mut cors = Value::Null;
        let signin = match &online {
            Some(online) => {
                let signin = format!("&signin={}.{}", online.port, online.token_hex);
                // First the same sign-in from the unlisted origin, which must be refused.
                let url = format!("{other_origin}/#{}", &signin[1..]);
                transcript.note("navigate", &url);
                page.call("Page.navigate", json!({ "url": url }))?;
                cors = signin_outcome(&mut page, SIGNIN_LIMIT)?;
                transcript.note("cors", &cors.to_string());
                signin
            }
            None => String::new(),
        };
        let url = format!("{origin}/#start={fragment}{signin}");
        transcript.note("navigate", &url);
        page.call("Page.navigate", json!({ "url": url }))?;
        Ok((online, cors, site, browser, page))
    })();
    let (mut online, cors, site, browser, mut page) = match opened {
        Ok(opened) => opened,
        Err(why) => {
            answer(&refuse(&why))?;
            return Err(why);
        }
    };
    let mut seen = 0;

    // The first answer: the page's, once its client is built.
    let began = Instant::now();
    let first_answer = loop {
        let value = evaluate(&mut page, "globalThis.eucSoakFirst ?? null")?;
        report(&page.events, &mut seen, index, &mut transcript);
        if let Some(line) = value.as_str() {
            break line.to_string();
        }
        if began.elapsed() > OPEN_LIMIT {
            break refuse(&format!(
                "the page built no client within {} s",
                OPEN_LIMIT.as_secs()
            ));
        }
        evaluate(
            &mut page,
            "new Promise((ok) => setTimeout(() => ok(0), 100))",
        )?;
    };
    answer(&first_answer)?;
    transcript.note("first", &first_answer);
    let signin = if online.is_some() {
        signin_outcome(&mut page, SIGNIN_LIMIT)?
    } else {
        Value::Null
    };
    transcript.note("signin", &signin.to_string());
    report(&page.events, &mut seen, index, &mut transcript);

    let browser_pid = browser.pid();
    let mut renderer = RendererCpu::default();
    let result = (|| -> Result<(), String> {
        while let Ok(line) = lines.recv() {
            if line.trim().is_empty() {
                continue;
            }
            let tool = serde_json::from_str::<Value>(&line).unwrap_or_default()["tool"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            match tool.as_str() {
                "soak_begin" => renderer.begin(browser_pid),
                "soak_end" => renderer.end(browser_pid),
                _ => {}
            }
            let script = format!(
                "globalThis.eucSoakCall({})",
                serde_json::to_string(&line).map_err(|e| e.to_string())?
            );
            transcript.note("call", &script);
            let out = evaluate(&mut page, &script)?;
            report(&page.events, &mut seen, index, &mut transcript);
            let out = out
                .as_str()
                .ok_or("the page's call answered no lines")?
                .to_string();
            if tool == "web_stats" {
                // The session is over: the services stop, and their lines join the transcript.
                if let Some(online) = &mut online {
                    online.proc.stop(Duration::from_secs(10));
                    for line in &online.proc.log {
                        transcript.note("online", line);
                    }
                }
                let stats = web_stats(&out, &renderer, &signin, &cors);
                transcript.note("answer", &stats);
                answer(&stats)?;
                continue;
            }
            transcript.note("answer", &out);
            answer(&out)?;
        }
        Ok(())
    })();
    report(&page.events, &mut seen, index, &mut transcript);
    drop(page);
    drop(browser);
    if let Some(mut online) = online {
        online.proc.stop(Duration::from_secs(10));
        for line in &online.proc.log {
            eprintln!("web client {index} online-accounts: {}", redact(line));
        }
        let _ = fs::remove_dir_all(&online.dir);
    }
    let _ = fs::remove_dir_all(&site);
    result
}

/// The CPU time of the browser's renderers over the soak's window, from `/proc` (Linux; VER-34,
/// reported, never judged).
#[derive(Debug, Default)]
struct RendererCpu {
    start: Option<(u64, Instant)>,
    window: Option<(u64, Duration)>,
}

impl RendererCpu {
    fn begin(&mut self, browser: u32) {
        self.start = renderer_ticks(browser).map(|t| (t, Instant::now()));
    }

    fn end(&mut self, browser: u32) {
        if let (Some((t0, at)), Some(t1)) = (self.start, renderer_ticks(browser)) {
            self.window = Some((t1.saturating_sub(t0), at.elapsed()));
        }
    }

    /// Renderer CPU seconds and the window's wall seconds.
    fn json(&self) -> Value {
        match self.window {
            // Linux counts in clock ticks of 1/100 s (USER_HZ).
            Some((ticks, wall)) => json!({
                "cpu_s": ticks as f64 / 100.0,
                "wall_s": wall.as_secs_f64(),
            }),
            None => Value::Null,
        }
    }
}

/// The user and system clock ticks of every renderer process under `browser`.
fn renderer_ticks(browser: u32) -> Option<u64> {
    let mut parent = std::collections::BTreeMap::new();
    let mut ticks = std::collections::BTreeMap::new();
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(rest) = stat.rfind(')').map(|at| &stat[at + 1..]) else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // After the name: state, ppid, ... utime (14th field overall), stime (15th).
        let ppid = fields.get(1).and_then(|f| f.parse::<u32>().ok());
        let cpu = fields
            .get(11)
            .zip(fields.get(12))
            .and_then(|(u, s)| Some(u.parse::<u64>().ok()? + s.parse::<u64>().ok()?));
        if let (Some(ppid), Some(cpu)) = (ppid, cpu) {
            parent.insert(pid, ppid);
            ticks.insert(pid, cpu);
        }
    }
    let under = |mut pid: u32| {
        for _ in 0..16 {
            match parent.get(&pid) {
                Some(&p) if p == browser => return true,
                Some(&p) if p > 1 => pid = p,
                _ => return false,
            }
        }
        false
    };
    let renderers = ticks.iter().filter(|(pid, _)| {
        under(**pid)
            && fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|c| String::from_utf8_lossy(&c).contains("--type=renderer"))
    });
    Some(renderers.map(|(_, t)| t).sum())
}

/// The `web_stats` answer: the page's numbers with the renderers' CPU and the sign-in's
/// outcomes. The shared gateway's counters are the host's (`euc_verify_scenes::gateway`).
fn web_stats(page: &str, renderer: &RendererCpu, signin: &Value, cors: &Value) -> String {
    let mut line: Value = serde_json::from_str(page).unwrap_or_default();
    if line.get("ok").is_none() {
        return page.to_string();
    }
    line["ok"]["renderer"] = renderer.json();
    // The ONLN-26 sign-in from the page's origin, and from the unlisted one (VER-34, judged).
    if !signin.is_null() || !cors.is_null() {
        line["ok"]["signin"] = signin.clone();
        line["ok"]["cors"] = cors.clone();
    }
    line.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_child_reads_its_arguments_and_refuses_others() {
        let args = launcher_args(Path::new("/s"), Path::new("/c"), Path::new("/o"));
        assert_eq!(args[0], "web-soak-child");
        let mut with_memory = args[1..].to_vec();
        with_memory.extend(
            [
                "--page-port",
                "4100",
                "--gateway-url",
                "https://127.0.0.1:4433/play",
                "--gateway-hash",
                "ab",
            ]
            .map(String::from),
        );
        with_memory.extend(["--memory-mb".into(), "4096".into()]);
        with_memory.extend(["--transcript".into(), "/t/web-client-2.log".into()]);
        let parsed = parse(&with_memory).unwrap();
        assert_eq!(parsed.online, Some(PathBuf::from("/o")));
        assert_eq!(
            parsed.transcript,
            Some(PathBuf::from("/t/web-client-2.log"))
        );
        assert_eq!(parsed.site, PathBuf::from("/s"));
        assert_eq!(parsed.page_port, 4100);
        assert_eq!(parsed.gateway_url, "https://127.0.0.1:4433/play");
        assert_eq!(parsed.gateway_hash, "ab");
        let mut no_port = with_memory.clone();
        let at = no_port.iter().position(|a| a == "4100").unwrap();
        no_port[at] = "0".into();
        assert!(parse(&no_port).is_err());
        assert_eq!(parsed.chromium, Some(PathBuf::from("/c")));
        assert!(parse(&["--site".into()]).is_err());
        assert!(
            parse(&["--site".into(), "/s".into()]).is_err(),
            "the gateway's arguments are needed"
        );
        assert!(parse(&["--bogus".into()]).is_err());
    }

    #[test]
    fn a_start_line_with_a_key_is_refused() {
        let line = json!({ "net_udp": { "role": "client", "client": 2, "server_port": 4000, "token": "00" } });
        assert_eq!(start_fields(&line), Ok((2, 4000)));
        let mut keyed = line.clone();
        keyed["net_udp"]["key"] = "00".into();
        assert!(start_fields(&keyed).is_err());
        let mut no_port = line.clone();
        no_port["net_udp"]["server_port"] = 0.into();
        assert!(start_fields(&no_port).is_err());
        assert!(refuse("why").contains("\"error\""));
    }

    #[test]
    fn web_stats_join_the_renderers_cpu_and_the_sign_in_to_the_pages() {
        let page = r#"{"ok":{"max_datagram":1211,"inbox_dropped":0},"images":[]}"#;
        let out: Value = serde_json::from_str(&web_stats(
            page,
            &RendererCpu::default(),
            &Value::Null,
            &Value::Null,
        ))
        .unwrap();
        assert_eq!(out["ok"]["max_datagram"], 1211);
        assert!(out["ok"]["renderer"].is_null());
        let err = r#"{"error":{"message":"no"}}"#;
        assert_eq!(
            web_stats(err, &RendererCpu::default(), &Value::Null, &Value::Null),
            err
        );
        let signin = json!({ "ok": true, "name": "web-soak-2", "profile_name": "web-soak-2" });
        let cors = json!({ "ok": false, "error": "transport: fetch failed" });
        let out: Value =
            serde_json::from_str(&web_stats(page, &RendererCpu::default(), &signin, &cors))
                .unwrap();
        assert_eq!(out["ok"]["signin"], signin);
        assert_eq!(out["ok"]["cors"], cors);
    }

    #[test]
    fn printed_lines_carry_no_signin_token() {
        let _ = SIGNIN_TOKEN.set("010a77beef".to_string());
        let token = SIGNIN_TOKEN.get().unwrap();
        let line = format!("blocked by CORS policy http://127.0.0.1:4100/#signin=39931.{token}");
        let out = redact(&line);
        assert!(
            !out.contains(token.as_str()) && out.contains(REDACTED),
            "{out}"
        );
    }

    #[test]
    fn the_services_allow_the_pages_origin_alone() {
        let text = online_settings("http://127.0.0.1:4100");
        assert!(
            text.contains("\"online.web_origins\": \"http://127.0.0.1:4100\","),
            "{text}"
        );
    }

    #[test]
    fn a_transcript_is_written_as_it_goes() {
        let path =
            std::env::temp_dir().join(format!("euc-web-soak-t-{}/t.log", std::process::id()));
        let mut t = Transcript::open(Some(&path));
        t.note("navigate", "http://127.0.0.1:1/#start=00");
        // Read while the transcript is still open: a killed child leaves this much.
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, "navigate: http://127.0.0.1:1/#start=00\n");
        drop(t);
        let _ = fs::remove_dir_all(path.parent().unwrap());
        Transcript::open(None).note("x", "y");
    }
}
