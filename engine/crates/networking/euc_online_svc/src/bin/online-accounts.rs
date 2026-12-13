//! `online-accounts`: the `Accounts`, `Parties`, `Social` and `Sessions` services, over one
//! store.
//!
//! ```text
//! online-accounts [--listen 127.0.0.1:50051] [--health 127.0.0.1:50052] [--party-cap 4]
//!                 [--residency-region <id>]
//!                 [--token-key-file <path> --join-key-file <path>]
//!                 [--protocol-id <u64>] [--session-server 127.0.0.1:40000]
//!                 [--session-region local] [--region <id>=<beacon ip:port>]...
//!                 [--session-gateway <region>=<https url>]...
//!                 [--tls-cert <path> --tls-key <path>]
//!                 [--settings <file>] [--token-expiry-s 30]
//!                 [--mint-per-account 6] [--mint-per-server-s 200]
//!                 [--dev-auth] [--dev-key <path>]    (tools builds only)
//!                 [--fleet agones-in-cluster --fleet-namespace <ns> --fleet-name <fleet>
//!                  --fleet-image <sha256 hex>]
//!                 [--fleet agones --fleet-api http://127.0.0.1:8001 --fleet-namespace <ns>
//!                  --fleet-name <fleet> --fleet-image <sha256 hex>]   (tools builds only)
//! ```
//!
//! Without `--tls-cert` and `--tls-key` the gRPC port is plain and must be a loopback address;
//! with both it serves TLS on any address (ONLN-18). The key file follows
//! `euc_online_svc::tls::read_tls_key_file`'s rules for a Kubernetes Secret volume, and both
//! files are reread every minute, so a rotated pair is served without a restart.
//!
//! Sessions run on `--session-server` (a static fleet), or on an Agones fleet. With `--fleet
//! agones-in-cluster` (ONLN-18) the services run in the cluster and reach the Kubernetes API at
//! `KUBERNETES_SERVICE_HOST` and `KUBERNETES_SERVICE_PORT` (an IP address and a port) over TLS,
//! trusting only the projected `ca.crt` and signing in with the projected service-account token
//! under `/var/run/secrets/kubernetes.io/serviceaccount`, reread before every call. With
//! `--fleet agones` they reach a local cluster through `kubectl proxy` (ONLN-05): plain HTTP to
//! a loopback `--fleet-api` only, in a `tools` build listening only on loopback. The cluster's game servers run the
//! image `--fleet-image` and carry the label `eucalyptus.dev/fleet: <--fleet-name>`, one Agones
//! `Fleet` per region (`cluster/up.sh`). `online.allocation_timeout_s` bounds each allocation.
//!
//! Private sessions (ONLN-04) mint connect tokens with transport's server-shared key from
//! `--token-key-file` and join tokens under the master join key from `--join-key-file`, each 32
//! raw bytes in a file only its owner can read. The keys never leave the service: no reply, log
//! line, audit entry or output holds them. A build without `tools` refuses to start without both
//! files. A `tools` build listening only on loopback reads or makes dev key files in the user's
//! own config directory, beside the dev sign-in key, and prints their paths, never their bytes.
//! `--session-server` is the one dedicated server private sessions name until ONLN-05's fleet
//! allocates them, `--session-region` its fleet region and `--protocol-id` the game's transport
//! protocol id. `--session-gateway region=url` names the static server's WebTransport gateway
//! as that region's sessions see it (ONLN-31): a browser client's join in a region with none is
//! `FAILED_PRECONDITION`. An Agones fleet reads each server's gateway from its port named `gateway`
//! instead (TRAN-43), and takes no `--session-gateway`. `--token-expiry-s`, `--mint-per-account` and `--mint-per-server-s` feed
//! `net.token_expiry_s`, `online.mint_per_account` and `online.mint_per_server_s` to
//! `SessionConfig::from_settings`; the service refuses to start when the per-server rate times
//! the lifetime, plus the burst, is over 32,768.
//!
//! `--settings` names the game's saved `online.*` values (`config/online-services.ron` in the
//! game's repository, ONLN-15): `online.party_cap`, `online.mint_per_account`,
//! `online.mint_per_server_s`, `online.fleet_regions`, `online.web_origins` and the connection limits
//! (`online.max_connections`, `online.idle_timeout_s`, `online.call_timeout_s`,
//! `online.connection_age_s`, ONLN-16) are read from it by key, and so is `net.gateway.path`, the
//! path in each Agones allocation's `web_gateway` URL (default `/play`, ONLN-31). A flag
//! overrides the file, for dev runs: `--party-cap` feeds `online.party_cap` (1 to 16, default
//! 4) to `PartiesConfig::from_settings`.
//!
//! On Linux the service refuses to start when its soft open-file limit cannot hold
//! `online.max_connections` (default 1,024) plus 64. A typical desktop's soft limit is 1,024:
//! raise it with `ulimit -n 1088` (or more) before starting, or lower `online.max_connections`
//! in the `--settings` file.
//!
//! `--region <id>=<beacon ip:port>`, once per region, names the fleet's regions and their ping
//! beacons, which `Regions.ListRegions` hands to clients; the first is the default a session
//! runs in and replaces `--session-region`. When `online.fleet_regions` is not empty, every
//! `--region` id must be one it names, or the service refuses to start. With no `--region`,
//! no region is listed and sessions run in `--session-region`. `--residency-region` is the data residency region new accounts get, a telemetry
//! region id, empty (none) by default; an invalid one is refused at startup (ONLN-13). Expired
//! invites, presence and idle party members are swept every `SWEEP_S`.
//!
//! `--dev-auth` turns on the `dev` platform with the key at `--dev-key` (default: the user's
//! own config directory), created on first use. It is refused unless both ports are loopback.

use std::net::SocketAddr;
use std::sync::Arc;

use euc_online_svc::fleet::{WEB_GATEWAY_PATH, WEB_GATEWAY_PATH_KEY};
use euc_online_svc::{
    serve_grpc_with, serve_health_with, Clock, MemoryStore, PartiesConfig, Platforms, ServeLimits,
    SocialStore, SystemClock, SWEEP_S,
};

struct Args {
    listen: SocketAddr,
    health: SocketAddr,
    dev_auth: bool,
    dev_key: Option<std::path::PathBuf>,
    party_cap: Option<i64>,
    residency_region: String,
    keys: euc_online_svc::KeyArgs,
    protocol_id: u64,
    session_server: SocketAddr,
    session_region: String,
    regions: Vec<euc_online::Region>,
    session_gateways: std::collections::BTreeMap<euc_online::RegionId, String>,
    settings: Option<std::path::PathBuf>,
    token_expiry_s: Option<i64>,
    mint_per_account: Option<i64>,
    mint_per_server_s: Option<i64>,
    fleet: FleetArgs,
    tls_cert: Option<std::path::PathBuf>,
    tls_key: Option<std::path::PathBuf>,
}

/// `--fleet` and its flags, as given.
#[derive(Default)]
struct FleetArgs {
    kind: Option<String>,
    api: Option<String>,
    namespace: Option<String>,
    name: Option<String>,
    image: Option<String>,
}

impl FleetArgs {
    fn any(&self) -> bool {
        self.kind.is_some()
            || self.api.is_some()
            || self.namespace.is_some()
            || self.name.is_some()
            || self.image.is_some()
    }
}

fn args() -> Result<Args, String> {
    let mut out = Args {
        listen: SocketAddr::from(([127, 0, 0, 1], 50051)),
        health: SocketAddr::from(([127, 0, 0, 1], 50052)),
        dev_auth: false,
        dev_key: None,
        party_cap: None,
        residency_region: String::new(),
        keys: euc_online_svc::KeyArgs::default(),
        protocol_id: 0,
        session_server: SocketAddr::from(([127, 0, 0, 1], 40000)),
        session_region: "local".into(),
        regions: Vec::new(),
        session_gateways: std::collections::BTreeMap::new(),
        settings: None,
        token_expiry_s: None,
        mint_per_account: None,
        mint_per_server_s: None,
        fleet: FleetArgs::default(),
        tls_cert: None,
        tls_key: None,
    };
    let int = |name: &str, value: String| -> Result<i64, String> {
        value.parse().map_err(|e| format!("{name}: {e}"))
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
            "--token-key-file" => out.keys.token_key_file = Some(value("--token-key-file")?.into()),
            "--join-key-file" => out.keys.join_key_file = Some(value("--join-key-file")?.into()),
            "--protocol-id" => {
                out.protocol_id = value("--protocol-id")?
                    .parse()
                    .map_err(|e| format!("--protocol-id: {e}"))?
            }
            "--session-server" => {
                out.session_server = value("--session-server")?
                    .parse()
                    .map_err(|e| format!("--session-server: {e}"))?
            }
            "--session-region" => out.session_region = value("--session-region")?,
            "--session-gateway" => {
                let text = value("--session-gateway")?;
                let (region, url) = text
                    .split_once('=')
                    .ok_or("--session-gateway: give region=https url")?;
                if !euc_online::valid_region_id(region) || !euc_online::valid_web_gateway(url) {
                    return Err(format!("--session-gateway: {text} is not region=https url"));
                }
                out.session_gateways
                    .insert(euc_online::RegionId(region.into()), url.into());
            }
            "--region" => out.regions.push(
                euc_online::Region::parse(&value("--region")?)
                    .map_err(|e| format!("--region: {e}"))?,
            ),
            "--settings" => out.settings = Some(value("--settings")?.into()),
            "--tls-cert" => out.tls_cert = Some(value("--tls-cert")?.into()),
            "--tls-key" => out.tls_key = Some(value("--tls-key")?.into()),
            "--token-expiry-s" => {
                let v = int("--token-expiry-s", value("--token-expiry-s")?)?;
                if !(5..=300).contains(&v) {
                    return Err("--token-expiry-s is 5 to 300".into());
                }
                out.token_expiry_s = Some(v);
            }
            "--mint-per-account" => {
                let v = int("--mint-per-account", value("--mint-per-account")?)?;
                if !(1..=60).contains(&v) {
                    return Err("--mint-per-account is 1 to 60".into());
                }
                out.mint_per_account = Some(v);
            }
            "--mint-per-server-s" => {
                let v = int("--mint-per-server-s", value("--mint-per-server-s")?)?;
                if !(1..=1000).contains(&v) {
                    return Err("--mint-per-server-s is 1 to 1000".into());
                }
                out.mint_per_server_s = Some(v);
            }
            "--dev-auth" => out.dev_auth = true,
            "--dev-key" => out.dev_key = Some(value("--dev-key")?.into()),
            "--fleet" => out.fleet.kind = Some(value("--fleet")?),
            "--fleet-api" => out.fleet.api = Some(value("--fleet-api")?),
            "--fleet-namespace" => out.fleet.namespace = Some(value("--fleet-namespace")?),
            "--fleet-name" => out.fleet.name = Some(value("--fleet-name")?),
            "--fleet-image" => out.fleet.image = Some(value("--fleet-image")?),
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

/// The fleet `--fleet` names, or `None` for the static fleet: `agones-in-cluster`, the
/// deployment mode, through the Kubernetes API over TLS as the pod's service account
/// (ONLN-18); or `agones`, through `kubectl proxy` on a loopback `--fleet-api`, in a `tools`
/// build listening only on loopback (ONLN-05 ruling R2).
/// The in-cluster fleet comes back twice: as the store's fleet, and for its self-check.
type Fleets = (
    Option<Arc<dyn euc_online_svc::fleet::Fleet>>,
    Option<Arc<euc_online_svc::fleet::AgonesFleet>>,
);

fn fleet(
    args: &Args,
    config: euc_online_svc::fleet::FleetConfig,
    gateway_path: Option<String>,
) -> Result<Fleets, String> {
    use euc_online_svc::fleet::AgonesFleet;
    let f = &args.fleet;
    if !f.any() {
        return Ok((None, None));
    }
    if !args.session_gateways.is_empty() {
        return Err("--session-gateway is for the static server; a fleet reads each server's gateway from its `gateway` port".into());
    }
    let kind = f.kind.as_deref().unwrap_or_default();
    let need =
        |v: &Option<String>, name: &str| v.clone().ok_or(format!("--fleet {kind} needs {name}"));
    let namespace = f.namespace.as_deref().unwrap_or("default");
    match kind {
        "agones-in-cluster" => {
            // No URL: the API is the cluster's own, so no flag can point the token elsewhere.
            if f.api.is_some() {
                return Err("--fleet agones-in-cluster takes no --fleet-api".into());
            }
            let fleet = Arc::new(
                AgonesFleet::in_cluster_from_env(
                    namespace,
                    &need(&f.name, "--fleet-name")?,
                    image(&need(&f.image, "--fleet-image")?)?,
                    config.allocation_timeout,
                )
                .map_err(|e| format!("--fleet agones-in-cluster: {e}"))?
                .with_gateway_path(gateway_path.as_deref().unwrap_or(WEB_GATEWAY_PATH))
                .map_err(|_| format!("{WEB_GATEWAY_PATH_KEY} is not a path"))?,
            );
            Ok((Some(fleet.clone()), Some(fleet)))
        }
        #[cfg(feature = "tools")]
        "agones" => {
            for addr in [args.listen, args.health] {
                if !euc_online_svc::is_loopback(addr.ip()) {
                    return Err(format!(
                        "--fleet agones listens only on loopback, but {addr} is not"
                    ));
                }
            }
            let fleet = AgonesFleet::new(
                &need(&f.api, "--fleet-api")?,
                namespace,
                &need(&f.name, "--fleet-name")?,
                image(&need(&f.image, "--fleet-image")?)?,
                config.allocation_timeout,
            )
            .map_err(|e| format!("--fleet-api: {e}"))?
            .with_gateway_path(gateway_path.as_deref().unwrap_or(WEB_GATEWAY_PATH))
            .map_err(|_| format!("{WEB_GATEWAY_PATH_KEY} is not a path"))?;
            Ok((Some(Arc::new(fleet)), None))
        }
        #[cfg(not(feature = "tools"))]
        "agones" => Err("--fleet agones needs a build with the tools feature".into()),
        _ => Err("--fleet is agones-in-cluster or agones".into()),
    }
}

/// `--fleet-image`: 64 lowercase hex characters.
fn image(hex: &str) -> Result<euc_online::ImageDigest, String> {
    let mut digest = [0u8; 32];
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("--fleet-image is 64 lowercase hex characters".into());
    }
    for (i, d) in digest.iter_mut().enumerate() {
        *d = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(euc_online::ImageDigest(digest))
}

#[cfg(feature = "tools")]
fn dev_dir() -> Result<std::path::PathBuf, String> {
    euc_online_svc::sessions::default_dev_key_dir()
}

#[cfg(not(feature = "tools"))]
fn dev_dir() -> Result<std::path::PathBuf, String> {
    Err("no dev keys without the tools feature".into())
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
        // First: the TLS load and the fleet API self-check log through it (#439 review F2).
        euc_online_svc::logging::install()?;
        let args = args()?;
        let tls_files = match (&args.tls_cert, &args.tls_key) {
            (Some(cert), Some(key)) => Some(euc_online_svc::tls::TlsFiles {
                cert: cert.clone(),
                key: key.clone(),
            }),
            (None, None) => None,
            _ => return Err("--tls-cert and --tls-key go together".into()),
        };
        if tls_files.is_none() && !euc_online_svc::is_loopback(args.listen.ip()) {
            return Err(format!(
                "plain gRPC listens only on loopback, but {} is not: give --tls-cert and --tls-key",
                args.listen
            ));
        }
        let platforms = platforms(&args)?;
        euc_online_svc::check_dev_binds(&platforms, &[args.listen, args.health])
            .map_err(|e| e.to_string())?;
        let settings = match &args.settings {
            Some(path) => euc_online_svc::OnlineSettings::load(path)
                .map_err(|e| format!("--settings: {e}"))?,
            None => euc_online_svc::OnlineSettings::empty(),
        };
        // A flag first, then the game's saved value; a reader keeps its default for neither.
        let session_config = euc_online_svc::SessionConfig::from_settings(|key| match key {
            euc_online_svc::sessions::TOKEN_EXPIRY_KEY => args.token_expiry_s,
            euc_online_svc::sessions::MINT_PER_ACCOUNT_KEY => {
                args.mint_per_account.or_else(|| settings.int(key))
            }
            euc_online_svc::sessions::MINT_PER_SERVER_KEY => {
                args.mint_per_server_s.or_else(|| settings.int(key))
            }
            _ => None,
        });
        let regions = if args.regions.is_empty() {
            None
        } else {
            let table = euc_online::RegionTable::new(args.regions.clone())
                .map_err(|e| format!("--region: {e}"))?;
            table
                .check_fleet_regions(&settings.fleet_regions())
                .map_err(|e| format!("--region: {e}"))?;
            Some(table)
        };
        session_config.check()?;
        // The connection limits are the operator's, from the saved values only.
        let mut limits = ServeLimits::from_settings(|key| settings.int(key));
        // The pages that may call from a browser (ONLN-26); a bad origin stops the service.
        limits.web_origins = euc_online_svc::WebOrigins::parse(
            &settings
                .text(euc_online_svc::WEB_ORIGINS_KEY)
                .unwrap_or_default(),
        )?;
        limits.check().map_err(|e| e.to_string())?;
        // A bad pair at start stops the service; later, a bad pair keeps the old one.
        let tls = match &tls_files {
            Some(files) => Some(euc_online_svc::tls::load(files).map_err(|e| e.to_string())?),
            None => None,
        };
        // Linux says how many descriptors the process may open; elsewhere there is no check.
        if let Ok(text) = std::fs::read_to_string("/proc/self/limits")
            && let Some(err) = euc_online_svc::check_descriptors(limits.max_connections, &text)
        {
            return Err(err.to_string());
        }
        let fleet_config =
            euc_online_svc::fleet::FleetConfig::from_settings(|key| settings.int(key));
        let (fleet, in_cluster) = fleet(
            &args,
            fleet_config,
            settings.text(euc_online_svc::fleet::WEB_GATEWAY_PATH_KEY),
        )?;
        let keys =
            euc_online_svc::load_session_keys(&args.keys, &[args.listen, args.health], dev_dir)?;
        for path in &keys.dev_files {
            eprintln!("online-accounts: dev session key file {}", path.display());
        }
        let host = euc_online_svc::session_host(
            args.protocol_id,
            &keys,
            args.session_server,
            euc_online::RegionId(args.session_region.clone()),
            &session_config,
        );
        let host = match regions {
            Some(table) => host.with_regions(table),
            None => host,
        };
        drop(keys);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async move {
            // D1: one authenticated read before serving. A configuration fault stops the
            // service; an unreachable API is retried in the background.
            let fleet_health = match in_cluster {
                Some(fleet) => {
                    let health = euc_online_svc::fleet::FleetApiHealth::default();
                    euc_online_svc::fleet::check_fleet_api(
                        fleet,
                        health.clone(),
                        std::time::Duration::from_secs(1),
                        |line: &str| eprintln!("online-accounts: {line}"),
                    )
                    .await
                    .map_err(|e| format!("fleet API self-check: {e}"))?;
                    Some(health)
                }
                None => None,
            };
            let grpc = tokio::net::TcpListener::bind(args.listen)
                .await
                .map_err(|e| format!("{}: {e}", args.listen))?;
            let health = tokio::net::TcpListener::bind(args.health)
                .await
                .map_err(|e| format!("{}: {e}", args.health))?;
            let listening = (
                grpc.local_addr().map_err(|e| e.to_string())?,
                health.local_addr().map_err(|e| e.to_string())?,
            );
            let dev_on = platforms.dev_on();
            let health = tokio::spawn(serve_health_with(health, dev_on, fleet_health, async {
                let _ = tokio::signal::ctrl_c().await;
            }));
            let config = PartiesConfig::from_settings(|key| {
                (key == euc_online_svc::PARTY_CAP_KEY)
                    .then(|| args.party_cap.or_else(|| settings.int(key)))
                    .flatten()
            });
            let store = MemoryStore::with_party_cap(config.party_cap)
                .with_residency_region(&args.residency_region)
                .map_err(|e| e.to_string())?
                .with_sessions(host, session_config.mint)
                .with_fleet_config(fleet_config);
            let store = Arc::new(match fleet {
                Some(fleet) => store.with_fleet(fleet),
                None if !args.session_gateways.is_empty() => store.with_fleet(Arc::new(
                    euc_online_svc::fleet::StaticFleet::new(args.session_server)
                        .with_web_gateways(args.session_gateways.clone()),
                )),
                None => store,
            });
            // The servers of sessions that end outside a `Sessions` call are released here.
            tokio::spawn(euc_online_svc::sessions::release_loop(
                store.clone(),
                std::time::Duration::from_secs(1),
            ));
            eprintln!(
                "online-accounts: listening on {}, health on {}",
                listening.0, listening.1
            );
            let swept = store.clone();
            tokio::spawn(async move {
                let mut every = tokio::time::interval(std::time::Duration::from_secs(SWEEP_S));
                loop {
                    every.tick().await;
                    let _ = swept.sweep(SystemClock.now_s());
                }
            });
            let stop = async {
                let _ = tokio::signal::ctrl_c().await;
            };
            match (tls, tls_files) {
                (Some(loaded), Some(files)) => {
                    let server = loaded.server.clone();
                    tokio::spawn(euc_online_svc::tls::reload(
                        loaded,
                        files,
                        euc_online_svc::tls::TLS_RELOAD_EVERY,
                    ));
                    euc_online_svc::serve_grpc_tls(
                        grpc,
                        store,
                        Arc::new(SystemClock),
                        platforms,
                        limits,
                        server,
                        stop,
                    )
                    .await
                }
                _ => {
                    serve_grpc_with(grpc, store, Arc::new(SystemClock), platforms, limits, stop)
                        .await
                }
            }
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
