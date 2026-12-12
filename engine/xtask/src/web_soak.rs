//! The browser client of a mixed net soak (VER-34): `xtask soak net --web-clients <n>` builds the
//! page (`xtask/fixtures/web_soak`) and the gateway, and the soak host starts one
//! `xtask web-soak-child` per browser client in place of an `eucalyptus-session` child.
//!
//! A child speaks the same lines as a native client's child (`euc_verify_scenes::udp`). Its
//! first stdin line is the client's `net_udp` start line, carrying the connect token the host
//! minted for this client alone, never the session key. The child then:
//! 1. starts the gateway on 127.0.0.1 with a development certificate, relaying from
//!    [`crate::web_net::RELAY_SOURCE`] (the one gateway the soak's server trusts) to the server's
//!    port, for the page's origin only, and reads its certificate hash;
//! 2. copies the page into its own folder, writes the gateway metas, serves it on loopback and
//!    opens it in headless Chromium with the start line in the URL fragment, which the static
//!    server never receives. No certificate-bypass or QUIC-forcing switch is on the launch;
//! 3. answers with the page's first line (`globalThis.eucSoakFirst`) once the client is built,
//!    then relays each call line to `globalThis.eucSoakCall` and prints what it returns: the
//!    record lines, then the answer line.
//!
//! It exits when its stdin closes, killing the browser and stopping the gateway, whose counters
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
use crate::web_net::{Proc, FORBIDDEN_SWITCHES, RELAY_SOURCE};

pub const USAGE: &str = "cargo run -p xtask -- web-soak-child --site <dir> --gateway <exe> [--chromium <exe>]   (started by the net soak's host, VER-34)";

/// The page fixture's manifest, from the engine folder.
pub const FIXTURE_SOAK: &str = "xtask/fixtures/web_soak/Cargo.toml";
/// The gateway's path.
const GATEWAY_PATH: &str = "/play";
/// The page steps the client from a timer in a headless tab, which Chromium must not slow.
pub const NO_THROTTLING: &[&str] = &[
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows",
];
/// How long the gateway may take to say where it listens.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long the page may take to open its session and build the client.
const OPEN_LIMIT: Duration = Duration::from_secs(60);

/// What the child is told on its command line, by the host's own build.
#[derive(Debug, PartialEq)]
pub struct ChildArgs {
    pub site: PathBuf,
    pub gateway: PathBuf,
    pub chromium: Option<PathBuf>,
}

pub fn parse(args: &[String]) -> Result<ChildArgs, String> {
    let (mut site, mut gateway, mut chromium) = (None, None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .map(PathBuf::from)
                .ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--site" => site = Some(value()?),
            "--gateway" => gateway = Some(value()?),
            "--chromium" => chromium = Some(value()?),
            // The host's memory limit holds this process, not the browser: read and unused.
            "--memory-mb" => drop(value()?),
            other => return Err(format!("web-soak-child: unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(ChildArgs {
        site: site.ok_or_else(|| format!("--site is needed\n{USAGE}"))?,
        gateway: gateway.ok_or_else(|| format!("--gateway is needed\n{USAGE}"))?,
        chromium,
    })
}

/// The launcher arguments the host passes to every browser client's child.
pub fn launcher_args(site: &Path, gateway: &Path, chromium: &Path) -> Vec<String> {
    vec![
        "web-soak-child".into(),
        "--site".into(),
        site.display().to_string(),
        "--gateway".into(),
        gateway.display().to_string(),
        "--chromium".into(),
        chromium.display().to_string(),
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
fn report(events: &[Value], seen: &mut usize, index: u64) {
    let mut lines = console_lines(events);
    lines.extend(page_errors(events));
    for line in lines.iter().skip(*seen) {
        eprintln!("web client {index}: {line}");
    }
    *seen = lines.len();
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
    let first = lines
        .recv()
        .map_err(|_| "stdin closed before the start line")?;
    let start: Value = serde_json::from_str(&first).unwrap_or_default();
    let (index, server_port) = match start_fields(&start) {
        Ok(fields) => fields,
        Err(why) => {
            answer(&refuse(&why))?;
            return Err(why);
        }
    };

    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("could not listen on loopback: {err}"))?;
    let page_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let origin = format!("http://127.0.0.1:{page_port}");
    let mut gateway_cmd = Command::new(&args.gateway);
    gateway_cmd
        .args(["--bind", "127.0.0.1:0"])
        .args(["--server", &format!("127.0.0.1:{server_port}")])
        .args(["--relay-source", RELAY_SOURCE, "--path", GATEWAY_PATH])
        .args(["--dev-cert", "localhost", "--dev-cert", "127.0.0.1"])
        .args(["--origin", &origin]);
    let opened = (|| -> Result<_, String> {
        let mut gateway = Proc::start("euc-webtransport-gw", gateway_cmd)?;
        let hash = gateway.wait_for("pin sha-256 ", START_LIMIT)?;
        let listening = gateway.wait_for("listening on ", START_LIMIT)?;
        let gateway_addr = listening
            .split_whitespace()
            .next()
            .ok_or("the gateway named no address")?
            .to_string();
        let url = format!("https://{gateway_addr}{GATEWAY_PATH}");
        let site = args
            .site
            .with_file_name(format!("web-soak-client-{index}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&site);
        copy_dir(&args.site, &site)?;
        let page_html = site.join("index.html");
        fs::write(
            &page_html,
            crate::web::page_with("web_soak", Some((&url, std::slice::from_ref(&hash)))),
        )
        .map_err(|e| format!("{}: {e}", page_html.display()))?;
        let root = site.clone();
        std::thread::spawn(move || listen(&listener, &root, false));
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
        let fragment: String = first.bytes().map(|b| format!("{b:02x}")).collect();
        page.call(
            "Page.navigate",
            json!({ "url": format!("{origin}/#start={fragment}") }),
        )?;
        Ok((gateway, site, browser, page))
    })();
    let (mut gateway, site, browser, mut page) = match opened {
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
        report(&page.events, &mut seen, index);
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

    let result = (|| -> Result<(), String> {
        while let Ok(line) = lines.recv() {
            if line.trim().is_empty() {
                continue;
            }
            let script = format!(
                "globalThis.eucSoakCall({})",
                serde_json::to_string(&line).map_err(|e| e.to_string())?
            );
            let out = evaluate(&mut page, &script)?;
            report(&page.events, &mut seen, index);
            let out = out
                .as_str()
                .ok_or("the page's call answered no lines")?
                .to_string();
            answer(&out)?;
        }
        Ok(())
    })();
    report(&page.events, &mut seen, index);
    drop(page);
    drop(browser);
    gateway.stop(Duration::from_secs(10));
    for line in &gateway.log {
        eprintln!("web client {index} gateway: {line}");
    }
    let _ = fs::remove_dir_all(&site);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_child_reads_its_arguments_and_refuses_others() {
        let args = launcher_args(Path::new("/s"), Path::new("/g"), Path::new("/c"));
        let mut with_memory = args[1..].to_vec();
        with_memory.extend(["--memory-mb".into(), "4096".into()]);
        let parsed = parse(&with_memory).unwrap();
        assert_eq!(parsed.site, PathBuf::from("/s"));
        assert_eq!(parsed.gateway, PathBuf::from("/g"));
        assert_eq!(parsed.chromium, Some(PathBuf::from("/c")));
        assert!(parse(&["--site".into()]).is_err());
        assert!(parse(&["--gateway".into(), "/g".into()]).is_err());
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
}
