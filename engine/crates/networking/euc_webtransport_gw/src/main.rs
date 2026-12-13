//! `euc-webtransport-gw`: the WebTransport gateway beside one dedicated server (TRAN-35).
//!
//! ```text
//! euc-webtransport-gw --server 127.0.0.1:7777 --origin https://play.example \
//!     (--cert cert.pem --key key.pem | --dev-cert localhost) [--bind [::]:4433]
//!     [--relay-source 127.0.0.13] [--path /play] [--max-sessions N] [--sessions-per-address N]
//!     [--max-ports N] [--ports-per-address N]
//!     [--attempts-per-s X] [--attempt-burst N] [--global-attempts-per-s N]
//!     [--datagrams-per-s N] [--handshake-timeout-ms N] [--idle-timeout-ms N]
//!     [--datagram-buffer-kb N] [--port-quarantine-s N]
//! ```
//!
//! The limits default to the transport settings' `net.gateway.*` defaults. `--dev-cert` makes a
//! development certificate a browser pins, and prints its SHA-256 for the page's
//! `serverCertificateHashes`; a deployment passes its own PEM pair.

use std::process::ExitCode;
use std::time::Duration;

use euc_webtransport_gw::{Gateway, GatewayConfig, GatewayError, KeyFile};

const USAGE: &str = "usage: euc-webtransport-gw --server ADDR --origin ORIGIN... \
                     (--cert PEM --key PEM | --dev-cert NAME...) [options]; see the crate docs";

enum Tls {
    Pem { cert: String, key: String },
    Dev(Vec<String>),
}

fn parse(args: &[String]) -> Result<(GatewayConfig, Tls), String> {
    let mut config = GatewayConfig::default();
    let (mut cert, mut key, mut dev) = (None, None, Vec::new());
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        let num = |v: String| {
            v.parse::<u64>()
                .map_err(|_| format!("{flag}: {v} is not a number"))
        };
        match flag.as_str() {
            "--bind" => config.bind = value()?.parse().map_err(|e| format!("--bind: {e}"))?,
            "--server" => config.server = value()?.parse().map_err(|e| format!("--server: {e}"))?,
            "--relay-source" => {
                config.relay_source = value()?
                    .parse()
                    .map_err(|e| format!("--relay-source: {e}"))?
            }
            "--path" => config.path = value()?,
            "--origin" => config.origins.push(value()?),
            "--cert" => cert = Some(value()?),
            "--key" => key = Some(value()?),
            "--dev-cert" => dev.push(value()?),
            "--max-sessions" => config.max_sessions = num(value()?)? as usize,
            "--sessions-per-address" => config.sessions_per_address = num(value()?)? as usize,
            "--max-ports" => config.max_ports = num(value()?)? as usize,
            "--ports-per-address" => config.ports_per_address = num(value()?)? as usize,
            "--attempts-per-s" => {
                config.attempts_per_s = value()?
                    .parse()
                    .map_err(|_| "--attempts-per-s is not a number".to_string())?
            }
            "--attempt-burst" => config.attempt_burst = num(value()?)? as f64,
            "--global-attempts-per-s" => config.global_attempts_per_s = num(value()?)? as f64,
            "--datagrams-per-s" => config.datagrams_per_s = num(value()?)? as f64,
            "--handshake-timeout-ms" => {
                config.handshake_timeout = Duration::from_millis(num(value()?)?)
            }
            "--idle-timeout-ms" => config.idle_timeout = Duration::from_millis(num(value()?)?),
            "--datagram-buffer-kb" => config.datagram_buffer_bytes = num(value()?)? as usize * 1024,
            "--port-quarantine-s" => config.port_quarantine = Duration::from_secs(num(value()?)?),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let tls = match (cert, key, dev.is_empty()) {
        (Some(cert), Some(key), true) => Tls::Pem { cert, key },
        (None, None, false) => Tls::Dev(dev),
        _ => return Err("give --cert and --key, or --dev-cert".into()),
    };
    Ok((config, tls))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn run(config: GatewayConfig, tls: Tls) -> Result<(), GatewayError> {
    let tls = match tls {
        Tls::Pem { cert, key } => {
            let cert = std::fs::read(&cert)?;
            // The production key: a bounded read into a buffer wiped on drop (TRAN-44).
            let key = KeyFile::read(std::path::Path::new(&key))?;
            euc_tls::QuicServerTls::from_pem(&cert, key.bytes(), &[b"h3"])?
        }
        Tls::Dev(names) => {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let dev = euc_tls::webtransport_dev_certificate(&names)?;
            tracing::info!(
                target: "euc.webtransport_gw",
                "development certificate for {names:?}; pin sha-256 {}",
                hex(&dev.sha256)
            );
            euc_tls::QuicServerTls::from_pem(
                dev.cert_pem.as_bytes(),
                dev.key_pem.as_bytes(),
                &[b"h3"],
            )?
        }
    };
    let gateway = Gateway::bind(config.clone(), &tls)?;
    tracing::info!(
        target: "euc.webtransport_gw",
        "listening on {} for {}, relaying to {} from {}",
        gateway.local_addr()?,
        config.path,
        config.server,
        config.relay_source
    );
    let stats = gateway.stats();
    tokio::select! {
        () = gateway.run() => {}
        () = shutdown() => {}
    }
    // The counters, once, when the gateway stops (KERN-45): `xtask web-net` reads them.
    println!("{}", stats.snapshot().line());
    Ok(())
}

/// SIGINT, or SIGTERM on unix.
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn main() -> ExitCode {
    tracing_subscriber::fmt().with_ansi(false).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (config, tls) = match parse(&args) {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("euc-webtransport-gw: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(config, tls)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("euc-webtransport-gw: {e}");
            ExitCode::FAILURE
        }
    }
}
