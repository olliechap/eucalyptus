//! `net-soak`: the net soak as a command (VER-05, MCP-23), behind `cargo run -p xtask -- soak net`.
//!
//! - `--transport loopback` (the default) runs [`euc_verify_bots::net_soak::run`]: the
//!   deterministic soak in one process, `gate.net_soak`.
//! - `--transport udp` runs [`euc_verify_bots::net_soak_udp::run`]: a server and its clients as
//!   `eucalyptus-session` processes on 127.0.0.1, `gate.net_soak_udp`. The children are the
//!   `eucalyptus-session` beside this binary, built from the same tree (L4): this binary refuses
//!   a dirty tree's build unless `--scratch` says the run is not evidence, refuses to be any
//!   build but the one xtask names in `EUC_EXPECT_BUILD` (and, without `--scratch`, to run with
//!   none named), and a child of another build is refused (exit 2). A run over UDP is at most
//!   an hour. SIGINT and SIGTERM close the session and kill every child before
//!   it exits 128 plus the signal's number; the run has its own deadline too (C16).
//!
//! Prints a screen of text, writes the report as JSON (at most 1 MB, overwritten each run) and
//! exits 0 green, 1 red, 2 for a usage error, a refused build or an inconclusive host (C8).

use std::path::PathBuf;
use std::process::ExitCode;

use euc_verify_bots::net_soak::{project_root, run, SoakBudgets, SoakConfig, Spike};
use euc_verify_bots::net_soak_udp::{self, Flood, Stop, UdpSoakConfig};
use euc_verify_bots::scenes::process::{Launcher, WebLauncher};
use euc_verify_bots::scenes::udp::WebClients;
use euc_verify_bots::{BrowserBounds, HostRule};

/// The report may not grow past this.
const REPORT_CAP: usize = 1_000_000;

const USAGE: &str = "usage: net-soak [--transport loopback|udp] [--minutes N | --seconds N] \
[--clients 1..=32] [--seed S] [--loss PCT] [--out FILE] [--flood RATE[:PAYLOAD]] [--scratch] \
[--spike]";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
    Loopback,
    Udp,
}

struct Args {
    transport: Transport,
    seconds: u64,
    clients: usize,
    seed: u64,
    out: Option<PathBuf>,
    flood: Option<Flood>,
    scratch: bool,
    /// NETC-28's loopback scenario: client 0's link at 400 ms for 2 ticks, 10 s in.
    spike: bool,
    /// Each link's loss in percent, when not the gate profile's 1% (NETC-25's 0% runs).
    loss_pct: Option<f32>,
    /// Of the clients, how many run in a browser page through the gateway (VER-34).
    web_clients: usize,
}

fn parse_flood(value: &str) -> Result<Flood, String> {
    let (rate, payload) = value.split_once(':').unwrap_or((value, "200"));
    let flood = Flood {
        rate_per_s: rate
            .parse()
            .map_err(|_| format!("--flood takes RATE[:PAYLOAD], not `{value}`"))?,
        payload_bytes: payload
            .parse()
            .map_err(|_| format!("--flood takes RATE[:PAYLOAD], not `{value}`"))?,
        max_s: None,
        max_datagrams: None,
    };
    flood.check()?;
    Ok(flood)
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args {
        transport: Transport::Loopback,
        seconds: 600,
        clients: 16,
        seed: 1,
        out: None,
        flood: None,
        scratch: false,
        spike: false,
        loss_pct: None,
        web_clients: 0,
    };
    while let Some(flag) = args.next() {
        if flag == "--scratch" {
            parsed.scratch = true;
            continue;
        }
        if flag == "--spike" {
            parsed.spike = true;
            continue;
        }
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let number = || {
            value
                .parse::<u64>()
                .map_err(|_| format!("{flag} takes a whole number, not `{value}`"))
        };
        match flag.as_str() {
            "--transport" => {
                parsed.transport = match value.as_str() {
                    "loopback" => Transport::Loopback,
                    "udp" => Transport::Udp,
                    _ => return Err(format!("--transport is loopback or udp, not `{value}`")),
                }
            }
            "--minutes" => parsed.seconds = number()?.saturating_mul(60),
            "--seconds" => parsed.seconds = number()?,
            "--clients" => parsed.clients = number()? as usize,
            "--seed" => parsed.seed = number()?,
            "--web-clients" => parsed.web_clients = number()? as usize,
            "--out" => parsed.out = Some(PathBuf::from(&value)),
            "--flood" => parsed.flood = Some(parse_flood(&value)?),
            "--loss" => {
                let pct: f32 = value
                    .parse()
                    .map_err(|_| format!("--loss takes a percentage, not `{value}`"))?;
                if !(0.0..=50.0).contains(&pct) {
                    return Err("--loss must be from 0 to 50 percent".into());
                }
                parsed.loss_pct = Some(pct);
            }
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    if !(1..=32).contains(&parsed.clients) {
        return Err("--clients must be from 1 to 32".into());
    }
    if parsed.web_clients > parsed.clients {
        return Err("--web-clients must be at most --clients".into());
    }
    if parsed.web_clients > 0 && parsed.transport != Transport::Udp {
        return Err("--web-clients is for --transport udp".into());
    }
    if !(1..=36_000).contains(&parsed.seconds) {
        return Err("the run must be from 1 second to 600 minutes".into());
    }
    if parsed.transport == Transport::Udp && parsed.seconds > net_soak_udp::MAX_UDP_SECONDS {
        return Err(format!(
            "a run over UDP is at most {} minutes: each child keeps its lists for an hour",
            net_soak_udp::MAX_UDP_SECONDS / 60
        ));
    }
    if parsed.transport == Transport::Loopback && (parsed.flood.is_some() || parsed.scratch) {
        return Err("--flood and --scratch are for --transport udp".into());
    }
    if parsed.transport == Transport::Udp && parsed.spike {
        return Err(
            "--spike is for --transport loopback: the UDP gate profile has no spike".into(),
        );
    }
    if parsed.spike && parsed.seconds < 20 {
        return Err("--spike needs at least 20 seconds: the spike is 10 s in".into());
    }
    Ok(parsed)
}

/// How each browser client's child starts (VER-34): `xtask soak net --web-clients` writes it to
/// `EUC_WEB_CHILD`, from its own build.
fn web_clients(count: usize) -> Result<Option<WebClients>, String> {
    if count == 0 {
        return Ok(None);
    }
    let text = std::env::var("EUC_WEB_CHILD").map_err(|_| {
        "--web-clients is run by `cargo run -p xtask -- soak net --transport udp --web-clients <n>`, which builds the page and says how to start it (EUC_WEB_CHILD)".to_string()
    })?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| "EUC_WEB_CHILD is not JSON".to_string())?;
    let exe = value["exe"].as_str().ok_or("EUC_WEB_CHILD names no exe")?;
    let args = value["args"]
        .as_array()
        .ok_or("EUC_WEB_CHILD has no args")?
        .iter()
        .map(|a| a.as_str().map(String::from))
        .collect::<Option<Vec<_>>>()
        .ok_or("EUC_WEB_CHILD's args are not text")?;
    Ok(Some(WebClients {
        count,
        launcher: WebLauncher {
            exe: PathBuf::from(exe),
            args,
            // The children's transcripts, which the run checks for the session key.
            gateway: value["gateway"].as_str().map(PathBuf::from),
            transcripts: Some(
                std::env::temp_dir().join(format!("euc-web-soak-{}", std::process::id())),
            ),
        },
    }))
}

/// The file `xtask soak net` copies this run's output into, which the key check reads (#1046
/// review C5).
const STEP_LOG_ENV: &str = "EUC_STEP_LOG";

/// Writes the report, at most [`REPORT_CAP`] bytes.
fn write_report(out: &PathBuf, report: &impl serde::Serialize) -> Result<(), String> {
    let text = serde_json::to_string_pretty(report)
        .map_err(|err| format!("the report did not serialise: {err}"))?;
    if text.len() > REPORT_CAP {
        return Err(format!(
            "the report is {} bytes, over {REPORT_CAP}: not written",
            text.len()
        ));
    }
    if let Some(dir) = out.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(out, text).map_err(|err| format!("{}: {err}", out.display()))?;
    println!("report: {}", out.display());
    Ok(())
}

fn loopback(args: &Args, budgets: &SoakBudgets) -> ExitCode {
    let gate = SoakConfig::gate(args.clients, args.seconds, args.seed);
    let report = run(
        &SoakConfig {
            // The nightly form: any shot the server never fired fails the run.
            strict_unfired: true,
            spike: args.spike.then(Spike::netc28),
            loss_pct: args.loss_pct.unwrap_or(gate.loss_pct),
            ..gate
        },
        budgets,
    );
    print!("{}", report.summary());
    let out = args
        .out
        .clone()
        .unwrap_or_else(|| project_root().join("engine/target/soak/net_soak.json"));
    if let Err(err) = write_report(&out, &report) {
        eprintln!("{err}");
        return ExitCode::from(1);
    }
    if report.passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn udp(args: &Args, budgets: &SoakBudgets) -> ExitCode {
    let build = euc_verify_bots::scenes::BUILD_IDENTITY;
    // A gate run is evidence only when both binaries came from one committed tree that xtask
    // just built (L4, #465 F2): xtask names the build it made in EUC_EXPECT_BUILD.
    let expected = std::env::var("EUC_EXPECT_BUILD").ok();
    if let Err(why) = net_soak_udp::check_build(build, expected.as_deref(), args.scratch) {
        eprintln!("{why}");
        if why.starts_with("REFUSED") {
            println!("{why}");
        }
        return ExitCode::from(2);
    }
    // SIGINT and SIGTERM only set a flag: the run sees it within 100 ms, closes the session and
    // kills every child before this process exits (C16).
    if let Err(err) = euc_platform::install_stop_signals() {
        eprintln!("net-soak over UDP: {err}");
        return ExitCode::from(2);
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe.with_file_name(format!(
            "eucalyptus-session{}",
            std::env::consts::EXE_SUFFIX
        )),
        Err(err) => {
            eprintln!("net-soak: its own path did not read: {err}");
            return ExitCode::from(2);
        }
    };
    let root = project_root();
    // The host probe's thresholds, from verification.settings.ron (C8).
    let rule = HostRule::load(&root);
    let gate = UdpSoakConfig::gate(args.clients, args.seconds, args.seed);
    let config = UdpSoakConfig {
        flood: args.flood,
        loss_pct: args.loss_pct.unwrap_or(gate.loss_pct),
        web_clients: args.web_clients,
        // The browser clients' bounds, from verification.settings.ron too (#1046 review C4).
        browser_bounds: BrowserBounds::load(&root),
        step_log: std::env::var_os(STEP_LOG_ENV).map(PathBuf::from),
        web: match web_clients(args.web_clients) {
            Ok(web) => web,
            Err(err) => {
                eprintln!("net-soak: {err}");
                return ExitCode::from(2);
            }
        },
        ..gate
    };
    let requested = || {
        euc_platform::stop_requested().map(|s| {
            let name = match s {
                euc_platform::StopSignal::Interrupt => "SIGINT",
                euc_platform::StopSignal::Terminate => "SIGTERM",
            };
            (name, s.number())
        })
    };
    let stop = Stop {
        requested: &requested,
        deadline: net_soak_udp::from_now(config.deadline()),
    };
    let launcher = Launcher {
        exe,
        root: root.clone(),
        workers: 1,
    };
    let mut report = net_soak_udp::run(&config, budgets, rule, &launcher, &stop);
    // The browser clients' transcripts were checked for the session key: they go now.
    if let Some(dir) = config
        .web
        .as_ref()
        .and_then(|w| w.launcher.transcripts.as_ref())
    {
        let _ = std::fs::remove_dir_all(dir);
    }
    report.scratch = args.scratch;
    print!("{}", report.summary());
    let out = args.out.clone().unwrap_or_else(|| {
        // A run with browser clients is VER-34's nightly step, reported apart.
        root.join(if config.web_clients > 0 {
            "engine/target/soak/net_soak_web.json"
        } else {
            "engine/target/soak/net_soak_udp.json"
        })
    });
    if let Err(err) = write_report(&out, &report) {
        eprintln!("{err}");
        if report.exit_code() == 0 {
            return ExitCode::from(1);
        }
    }
    ExitCode::from(report.exit_code())
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let budgets = match SoakBudgets::from_specs(&project_root()) {
        Ok(budgets) => budgets,
        Err(err) => {
            eprintln!("the specs' budget rows did not read: {err}");
            return ExitCode::from(2);
        }
    };
    match args.transport {
        Transport::Loopback => loopback(&args, &budgets),
        Transport::Udp => udp(&args, &budgets),
    }
}
