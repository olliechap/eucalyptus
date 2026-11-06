//! `online-accounts`: the `Accounts`, `Parties` and `Social` services, over one store.
//!
//! ```text
//! online-accounts [--listen 127.0.0.1:50051] [--health 127.0.0.1:50052] [--party-cap 4]
//!                 [--residency-region <id>]
//!                 [--dev-auth] [--dev-key <path>]    (tools builds only)
//! ```
//!
//! `--party-cap` is for dev runs: it feeds `online.party_cap` (1 to 16, default 4) to
//! `PartiesConfig::from_settings`. Deployed services take the game's resolved setting from
//! ONLN-05 on. `--residency-region` is the data residency region new accounts get, a telemetry
//! region id, empty (none) by default; an invalid one is refused at startup (ONLN-13). Expired
//! invites, presence and idle party members are swept every `SWEEP_S`.
//!
//! `--dev-auth` turns on the `dev` platform with the key at `--dev-key` (default: the user's
//! own config directory), created on first use. It is refused unless both ports are loopback.

use std::net::SocketAddr;
use std::sync::Arc;

use euc_online_svc::{
    serve_grpc, serve_health, Clock, MemoryStore, PartiesConfig, Platforms, SocialStore,
    SystemClock, SWEEP_S,
};

struct Args {
    listen: SocketAddr,
    health: SocketAddr,
    dev_auth: bool,
    dev_key: Option<std::path::PathBuf>,
    party_cap: Option<i64>,
    residency_region: String,
}

fn args() -> Result<Args, String> {
    let mut out = Args {
        listen: SocketAddr::from(([127, 0, 0, 1], 50051)),
        health: SocketAddr::from(([127, 0, 0, 1], 50052)),
        dev_auth: false,
        dev_key: None,
        party_cap: None,
        residency_region: String::new(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--listen" => {
                out.listen = value("--listen")?
                    .parse()
                    .map_err(|e| format!("--listen: {e}"))?
            }
            "--health" => {
                out.health = value("--health")?
                    .parse()
                    .map_err(|e| format!("--health: {e}"))?
            }
            "--party-cap" => {
                let cap: u32 = value("--party-cap")?
                    .parse()
                    .map_err(|e| format!("--party-cap: {e}"))?;
                if !euc_online::social::PARTY_CAP_RANGE.contains(&cap) {
                    return Err("--party-cap is 1 to 16".into());
                }
                out.party_cap = Some(i64::from(cap));
            }
            "--residency-region" => {
                out.residency_region =
                    euc_online_svc::residency_region_arg(&value("--residency-region")?)?
            }
            "--dev-auth" => out.dev_auth = true,
            "--dev-key" => out.dev_key = Some(value("--dev-key")?.into()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(out)
}

#[cfg(feature = "tools")]
fn platforms(args: &Args) -> Result<Platforms, String> {
    let platforms = Platforms::new();
    if !args.dev_auth {
        return Ok(platforms);
    }
    let path = match &args.dev_key {
        Some(path) => path.clone(),
        None => euc_online::dev::default_key_path().map_err(|e| e.to_string())?,
    };
    let key = euc_online::dev::DevKey::read_or_create(&path).map_err(|e| e.to_string())?;
    Ok(platforms.with(Arc::new(euc_online_svc::DevAuth::new(key))))
}

#[cfg(not(feature = "tools"))]
fn platforms(args: &Args) -> Result<Platforms, String> {
    if args.dev_auth || args.dev_key.is_some() {
        return Err("--dev-auth needs a build with the tools feature".into());
    }
    Ok(Platforms::new())
}

fn main() {
    let result = (|| -> Result<(), String> {
        let args = args()?;
        let platforms = platforms(&args)?;
        euc_online_svc::check_dev_binds(&platforms, &[args.listen, args.health])
            .map_err(|e| e.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async move {
            let grpc = tokio::net::TcpListener::bind(args.listen)
                .await
                .map_err(|e| format!("{}: {e}", args.listen))?;
            let health = tokio::net::TcpListener::bind(args.health)
                .await
                .map_err(|e| format!("{}: {e}", args.health))?;
            let dev_on = platforms.dev_on();
            let health = tokio::spawn(serve_health(health, dev_on, async {
                let _ = tokio::signal::ctrl_c().await;
            }));
            let config = PartiesConfig::from_settings(|key| {
                (key == euc_online_svc::PARTY_CAP_KEY)
                    .then_some(args.party_cap)
                    .flatten()
            });
            let store = Arc::new(
                MemoryStore::with_party_cap(config.party_cap)
                    .with_residency_region(&args.residency_region)
                    .map_err(|e| e.to_string())?,
            );
            let swept = store.clone();
            tokio::spawn(async move {
                let mut every = tokio::time::interval(std::time::Duration::from_secs(SWEEP_S));
                loop {
                    every.tick().await;
                    let _ = swept.sweep(SystemClock.now_s());
                }
            });
            serve_grpc(grpc, store, Arc::new(SystemClock), platforms, async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await
            .map_err(|e| e.to_string())?;
            let _ = health.await;
            Ok(())
        })
    })();
    if let Err(err) = result {
        eprintln!("online-accounts: {err}");
        std::process::exit(1);
    }
}
