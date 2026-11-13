//! `online-beacon`: one fleet region's ping beacon (ONLN-06's protocol, ONLN-15's caps).
//!
//! ```text
//! online-beacon [--listen 127.0.0.1:40001] [--settings <file>]
//!               [--reply-rate 10] [--reply-burst 20] [--global-rate 5000]
//! ```
//!
//! It answers a 16-byte ping with a 16-byte pong and nothing else, so it cannot amplify. The
//! reply caps are always on: one source (an IPv4 address or an IPv6 /64) gets at most
//! `online.beacon_reply_rate` pongs a second after a burst of `online.beacon_reply_burst`, and
//! every source together at most `online.beacon_global_rate` a second. The three are read by
//! key from the game's saved `online.*` values at `--settings`
//! (`config/online-services.ron`); a flag overrides the file, for dev runs. The table of
//! sources is keyed by a random key made at start, which is never printed or stored.
//!
//! A plain UDP loop on one thread: no async runtime, no state per source beyond the fixed
//! table, and no log line that names a source address.

use std::net::SocketAddr;
use std::time::Duration;

use euc_online::{BeaconResponder, BeaconStats};
use euc_transport::{Key, NetInstant, UdpIo};

/// Datagrams handled per poll.
const BATCH: usize = 256;
/// How long the loop sleeps when a poll found nothing.
const IDLE: Duration = Duration::from_millis(1);
/// How often the counts are logged.
const REPORT_US: u64 = 60_000_000;

struct Args {
    listen: SocketAddr,
    settings: Option<std::path::PathBuf>,
    reply_rate: Option<i64>,
    reply_burst: Option<i64>,
    global_rate: Option<i64>,
}

fn args() -> Result<Args, String> {
    let mut out = Args {
        listen: SocketAddr::from(([127, 0, 0, 1], 40_001)),
        settings: None,
        reply_rate: None,
        reply_burst: None,
        global_rate: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        let int = |name: &str, text: String, max: i64| -> Result<Option<i64>, String> {
            let v: i64 = text.parse().map_err(|e| format!("{name}: {e}"))?;
            if !(1..=max).contains(&v) {
                return Err(format!("{name} is 1 to {max}"));
            }
            Ok(Some(v))
        };
        match arg.as_str() {
            "--listen" => {
                out.listen = value("--listen")?
                    .parse()
                    .map_err(|e| format!("--listen: {e}"))?
            }
            "--settings" => out.settings = Some(value("--settings")?.into()),
            "--reply-rate" => out.reply_rate = int("--reply-rate", value("--reply-rate")?, 1_000)?,
            "--reply-burst" => {
                out.reply_burst = int("--reply-burst", value("--reply-burst")?, 1_000)?
            }
            "--global-rate" => {
                out.global_rate = int("--global-rate", value("--global-rate")?, 1_000_000)?
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(out)
}

fn run() -> Result<(), String> {
    let args = args()?;
    let settings = match &args.settings {
        Some(path) => {
            euc_online_svc::OnlineSettings::load(path).map_err(|e| format!("--settings: {e}"))?
        }
        None => euc_online_svc::OnlineSettings::empty(),
    };
    let limits = euc_online_svc::beacon_limits(
        &settings,
        args.reply_rate,
        args.reply_burst,
        args.global_rate,
    );
    let key = Key::random().map_err(|_| "no OS randomness".to_string())?;
    let io = UdpIo::bind(args.listen).map_err(|e| format!("{}: {e}", args.listen))?;
    let mut beacon = BeaconResponder::with_limits(io, limits, key);
    eprintln!(
        "online-beacon: listening on {}, {} replies/s per source (burst {}), {} replies/s in all",
        beacon.local_addr(),
        limits.reply_rate,
        limits.reply_burst,
        limits.global_rate
    );
    let mut total = BeaconStats::default();
    // The process's one clock read per poll: the IO edge's wall clock, as transport's is.
    let mut reported = NetInstant::now();
    loop {
        let now = NetInstant::now();
        let stats = beacon.poll(now, BATCH);
        total.answered += stats.answered;
        total.dropped += stats.dropped;
        total.capped += stats.capped;
        if stats == BeaconStats::default() {
            std::thread::sleep(IDLE);
        }
        if now.since(reported) >= REPORT_US {
            // Counts only: never a source address.
            eprintln!(
                "online-beacon: answered {}, capped {}, dropped {} in the last minute",
                total.answered, total.capped, total.dropped
            );
            total = BeaconStats::default();
            reported = now;
        }
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("online-beacon: {err}");
        std::process::exit(1);
    }
}
