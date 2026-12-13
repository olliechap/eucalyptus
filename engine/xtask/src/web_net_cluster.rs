//! `xtask web-net --cluster` (TRAN-43): a browser client joins a real Agones-allocated fixture
//! server on the local kind cluster through the WebTransport gateway beside it in its pod.
//! Ruling: `reviews/tran43-design-ruling.md` (call 2, design (a), C1 to C9).
//!
//! The run, against the cluster `cluster/up.sh` brought up and `cluster/proxy.sh`'s API:
//! 1. builds the page fixture (`xtask/fixtures/web_net`) for wasm32 and `online-accounts` (tools)
//!    natively;
//! 2. starts the online services on loopback as `tests/cluster.rs` does (`--fleet agones`), signs
//!    in with a dev token, makes a party and a private session in the gateway's region and joins
//!    it with `join_session_over(session, WebTransport)`: the services allocate a fixture server
//!    and mint the token (C1);
//! 3. checks the allocation's `web_gateway` is `https://<node address>:<gateway port>/play` of the
//!    allocated `GameServer`, that the pod runs the gateway image by digest, and that the gateway
//!    mounts neither the connect-token key nor a service-account token (C3, C4, C8); then follows
//!    the pod's `server`, `gateway` and Agones sidecar logs from the start;
//! 4. serves the page on `up.sh`'s fixed origin and opens it in headless Chromium at that URL,
//!    pinned by the leaf's hash, with the token only in the URL fragment (`#fleet-token=`, C6);
//! 5. passes when the page logs `connected` and then `closed`, Agones removes the server, the
//!    fixture admitted one player relayed from the relay source with no relay fault, the gateway
//!    ended with an open-file soft limit of at least `net.gateway.max_ports` plus 64 and one
//!    session with no refused or dropped datagram, its `restartCount` is 0, and no log holds the
//!    token, the session's join key or the gateway's TLS key (C6, C7).
//!
//! Without `EUC_ONLINE_CLUSTER` it fails, never passes (R4.1).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use euc_online::dev::{sign_in_token, DevKey};
use euc_online::join::{JoinKey, JOIN_KEY_ID};
use euc_online::{
    grpc_web, Call, GrpcWebConnector, GrpcWebDriver, GrpcWebEndpoint, GrpcWebTransport, ModeId,
    OnlineClient, OnlineError, PlatformToken, PlayTransport, RegionId, ServerAllocation, SessionId,
    StatusCode,
};

use crate::web::{console_lines, evaluate, listen, page_errors};
use crate::web_net::{
    counters, Proc, CLOSED_LINE, CONNECTED_LINE, FAILED_LINE, FORBIDDEN_SWITCHES, OPEN_LINE,
};

pub const NOT_UP: &str =
    "EUC_ONLINE_CLUSTER is not set: run engine/crates/networking/euc_online_svc/cluster/up.sh and proxy.sh, and point it at cluster/.out";
/// The gateway's path (`net.gateway.path`'s default, which the pod template sets).
const GATEWAY_PATH: &str = "/play";
/// `net.gateway.max_ports`'s default plus the gateway's margin (TRAN-43, call 1).
pub const OPEN_FILES_NEED: u64 = 1024 + 64;
/// How long the leaf the page pins is valid (`euc_tls::DEV_CERT_VALIDITY`, 13 days).
const LEAF_VALID_S: u64 = 13 * 24 * 3600;
/// Agones's SDK sidecar, the one container that holds the pod's token.
const AGONES_SIDECAR: &str = "agones-gameserver-sidecar";
/// Where Kubernetes mounts a service-account token.
const TOKEN_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
/// How long a step on the cluster may take.
const STEP: Duration = Duration::from_secs(60);
/// How long the page may take to log `connected`, and then `closed`.
const CONNECT_LIMIT: Duration = Duration::from_secs(40);
const CLOSE_LIMIT: Duration = Duration::from_secs(20);

/// What up.sh (and proxy.sh) wrote to `cluster.env`.
pub struct Cluster {
    dir: PathBuf,
    env: BTreeMap<String, String>,
}

impl Cluster {
    pub fn load() -> Result<Self, String> {
        let dir = std::env::var("EUC_ONLINE_CLUSTER").map_err(|_| NOT_UP.to_string())?;
        let text = fs::read_to_string(Path::new(&dir).join("cluster.env"))
            .map_err(|e| format!("{dir}/cluster.env: {e}; is the cluster up?"))?;
        let cluster = Self {
            dir: dir.into(),
            env: parse_env(&text),
        };
        if !cluster.env.contains_key("api") {
            return Err("cluster.env has no api: run cluster/proxy.sh first".into());
        }
        if !cluster.env.contains_key("gateway_sha256") {
            return Err("cluster.env has no gateway: re-run cluster/up.sh (TRAN-43)".into());
        }
        let nodes = cluster.kubectl_in("default", &["get", "nodes", "-o", "name"])?;
        if !nodes.contains("node/") {
            return Err("the cluster is not reachable".into());
        }
        Ok(cluster)
    }

    fn get(&self, key: &str) -> Result<&str, String> {
        self.env
            .get(key)
            .map(String::as_str)
            .ok_or_else(|| format!("cluster.env has no {key}"))
    }

    fn kubectl_command(&self, namespace: &str) -> Result<Command, String> {
        let mut command = Command::new(self.get("kubectl")?);
        command
            .env("KUBECONFIG", self.get("kubeconfig")?)
            .args(["-n", namespace]);
        Ok(command)
    }

    /// kubectl in `namespace`; an error carries its stderr only.
    fn kubectl_in(&self, namespace: &str, args: &[&str]) -> Result<String, String> {
        let out = self
            .kubectl_command(namespace)?
            .args(args)
            .output()
            .map_err(|e| format!("kubectl: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "kubectl {}: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn kubectl(&self, args: &[&str]) -> Result<String, String> {
        self.kubectl_in(self.get("namespace")?, args)
    }

    /// A field by JSONPath; never the whole object (R1.3).
    fn field(&self, kind: &str, name: &str, path: &str) -> Result<String, String> {
        self.kubectl(&["get", kind, name, "-o", &format!("jsonpath={path}")])
    }

    /// The allocated game server whose session annotation is `session`, if any.
    fn allocated_for(&self, session: SessionId) -> Result<Option<String>, String> {
        let rows = self.kubectl(&[
            "get",
            "gameservers",
            "-o",
            "jsonpath={range .items[*]}{.metadata.name} {.status.state} {.metadata.annotations.eucalyptus\\.dev/session}{\"\\n\"}{end}",
        ])?;
        let hex = format!("{:032x}", session.0);
        Ok(rows.lines().find_map(|row| {
            let mut cols = row.split(' ');
            let (name, state, s) = (cols.next()?, cols.next()?, cols.next()?);
            (state == "Allocated" && s == hex).then(|| name.to_string())
        }))
    }

    /// Follows one container's log from its start (`kubectl logs -f`).
    fn follow(&self, pod: &str, container: &str, name: &'static str) -> Result<Proc, String> {
        let mut command = self.kubectl_command(self.get("namespace")?)?;
        command.args(["logs", "-f", pod, "-c", container]);
        Proc::start(name, command)
    }
}

pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Whether the leaf `up.sh` issued at `issued` (unix seconds) is still valid at `now`, with an
/// hour to spare. Chrome refuses an expired pinned certificate with an unhelpful error.
pub fn leaf_fresh(issued: u64, now: u64) -> Result<(), String> {
    if now + 3600 >= issued + LEAF_VALID_S {
        return Err(format!(
            "the gateway's leaf was issued {} days ago and is valid for 13: re-run up.sh",
            now.saturating_sub(issued) / 86_400
        ));
    }
    Ok(())
}

/// The allocation's connect token as the bytes the page's `decode_token` reads (the same layout
/// `web_net_server` writes).
pub fn encode_token(allocation: &ServerAllocation) -> Result<Vec<u8>, String> {
    let token = &allocation.token;
    let p = &token.public;
    let mut out = Vec::new();
    out.extend_from_slice(&p.protocol_id.to_le_bytes());
    out.extend_from_slice(&p.created.to_le_bytes());
    out.extend_from_slice(&p.expires.to_le_bytes());
    out.extend_from_slice(&p.nonce);
    out.extend_from_slice(&p.timeout_s.to_le_bytes());
    out.extend_from_slice(&p.client_to_server_key.0);
    out.extend_from_slice(&p.server_to_client_key.0);
    out.push(u8::try_from(p.server_addrs.len()).map_err(|_| "too many server addresses")?);
    for addr in &p.server_addrs {
        match addr {
            SocketAddr::V4(v4) => {
                out.extend_from_slice(&v4.ip().octets());
                out.extend_from_slice(&v4.port().to_le_bytes());
            }
            SocketAddr::V6(_) => return Err("the page reads IPv4 server addresses only".into()),
        }
    }
    out.extend_from_slice(&token.private_sealed[..]);
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A signed-in client of the services.
struct Player {
    client: OnlineClient<GrpcWebTransport>,
    io: (GrpcWebDriver, GrpcWebConnector),
}

impl Player {
    fn wait<R>(&mut self, mut call: Call<R>) -> Result<R, String> {
        let give_up = Instant::now() + STEP;
        loop {
            self.io.1.connect(Instant::now());
            self.io.0.drive(Instant::now());
            if let Poll::Ready(result) = self.client.poll(&mut call) {
                return result.map_err(|e| format!("{:?}: {e:?}", call.method()));
            }
            if Instant::now() > give_up {
                return Err(format!("{:?} never finished", call.method()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn join_web(&mut self, session: SessionId) -> Result<ServerAllocation, String> {
        let give_up = Instant::now() + STEP;
        loop {
            let call = self
                .client
                .join_session_over(session, PlayTransport::WebTransport)
                .map_err(|e| format!("join: {e:?}"))?;
            let mut call = call;
            let result = loop {
                self.io.1.connect(Instant::now());
                self.io.0.drive(Instant::now());
                if let Poll::Ready(result) = self.client.poll(&mut call) {
                    break result;
                }
                if Instant::now() > give_up {
                    return Err("the join never finished".into());
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            match result {
                Ok(allocation) => return Ok(allocation),
                Err(OnlineError::Status {
                    code: StatusCode::Unavailable,
                    ..
                }) if Instant::now() < give_up => std::thread::sleep(Duration::from_millis(200)),
                Err(err) => return Err(format!("join: {err:?}")),
            }
        }
    }
}

/// The verdicts on a finished cluster run's lines. `Err` lists every failure.
pub fn judge(
    page: &[String],
    errors: &[String],
    server: &[String],
    gateway: &[String],
    relay_source: &str,
) -> Result<(), String> {
    let mut problems = Vec::new();
    let has = |prefix: &str| page.iter().any(|l| l.starts_with(prefix));
    for (what, line) in [
        ("open", OPEN_LINE),
        ("connected", CONNECTED_LINE),
        ("closed", CLOSED_LINE),
    ] {
        if !has(line) {
            problems.push(format!("the page did not log {what} ({line:?})"));
        }
    }
    if let Some(failed) = page.iter().find(|l| l.starts_with(FAILED_LINE)) {
        problems.push(format!("the page failed: {failed}"));
    }
    for error in errors {
        problems.push(format!("the page logged an error: {error}"));
    }
    let admits: Vec<&str> = server
        .iter()
        .filter_map(|l| {
            l.split_once("fleet_fixture: admitted a player")
                .map(|(_, r)| r)
        })
        .collect();
    if admits.len() != 1 {
        problems.push(format!(
            "the fixture admitted {} players, not 1",
            admits.len()
        ));
    }
    for admit in &admits {
        let remote = admit
            .split_whitespace()
            .find_map(|f| f.strip_prefix("remote="))
            .unwrap_or("");
        let ip = remote.rsplit_once(':').map(|(ip, _)| ip).unwrap_or("");
        if ip != relay_source {
            problems.push(format!(
                "the player's datagrams came from {remote:?}, not the relay source {relay_source}"
            ));
        }
    }
    match server.iter().find_map(|l| {
        l.split_once("fleet_fixture: counters ")
            .map(|(_, rest)| counters(rest))
    }) {
        None => problems.push("the fixture printed no counters when it stopped".into()),
        Some(c) => {
            if c.get("relay_frames").copied().unwrap_or(0) == 0 {
                problems.push("the fixture relayed no frame".into());
            }
            for name in ["relay_untrusted", "relay_malformed", "relay_peer_changed"] {
                match c.get(name) {
                    Some(0) => {}
                    Some(n) => problems.push(format!("the fixture counted {name}={n}")),
                    None => problems.push(format!("the fixture's counters lack {name}")),
                }
            }
        }
    }
    match gateway
        .iter()
        .find_map(|l| l.split_once("open files: ").map(|(_, r)| r))
    {
        None => problems.push("the gateway logged no open-files line".into()),
        Some(line) => {
            // "soft <before> before, <after> after, hard <hard>, need <need>, ..."
            let after = line
                .split(", ")
                .find_map(|p| p.strip_suffix(" after"))
                .unwrap_or("");
            let ok =
                after == "unlimited" || after.parse::<u64>().is_ok_and(|v| v >= OPEN_FILES_NEED);
            if !ok {
                problems.push(format!(
                    "the gateway's soft open-file limit is {after:?}, below {OPEN_FILES_NEED}: {line}"
                ));
            }
        }
    }
    if !gateway.iter().any(|l| l.contains("listening on ")) {
        problems.push("the gateway logged no listening line".into());
    }
    match gateway.iter().find_map(|l| {
        l.split_once("euc-webtransport-gw stats: ")
            .map(|(_, rest)| counters(rest))
    }) {
        None => problems.push("the gateway printed no stats when it stopped".into()),
        Some(c) => {
            for name in [
                "datagrams_dropped",
                "datagrams_shed",
                "refused_datagram_size",
            ] {
                match c.get(name) {
                    Some(0) => {}
                    Some(n) => problems.push(format!("the gateway counted {name}={n}")),
                    None => problems.push(format!("the gateway's stats lack {name}")),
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
        Ok(())
    } else {
        Err(problems.join("\n  "))
    }
}

/// Fails naming `what` when any of `needles` is in any of `logs`, and when a log is empty: a
/// selector that matches nothing would make its search pass without looking (review C2).
pub fn check_secrets(logs: &[(&str, &str)], needles: &[(&str, String)]) -> Result<(), String> {
    let mut problems = Vec::new();
    for (log, text) in logs {
        if text.trim().is_empty() {
            problems.push(format!(
                "the {log} log is empty, so searching it proves nothing"
            ));
        }
        for (what, needle) in needles {
            if !needle.is_empty()
                && (text.contains(needle.as_str()) || text.contains(&needle.to_uppercase()))
            {
                problems.push(format!("the {log} log holds {what}"));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n  "))
    }
}

/// The mounts of each of the pod's containers, `name -> [(path, volume)]`.
fn mounts(cluster: &Cluster, pod: &str) -> Result<BTreeMap<String, Vec<(String, String)>>, String> {
    let mut out = BTreeMap::new();
    for list in ["initContainers", "containers"] {
        let rows = cluster.field(
            "pod",
            pod,
            &format!(
                "{{range .spec.{list}[*]}}{{.name}}{{\"\\t\"}}{{range .volumeMounts[*]}}{{.mountPath}}={{.name}}{{\" \"}}{{end}}{{\"\\n\"}}{{end}}"
            ),
        )?;
        for row in rows.lines() {
            let (container, list) = row.split_once('\t').unwrap_or((row, ""));
            let pairs = list
                .split(' ')
                .filter_map(|m| m.split_once('='))
                .map(|(p, v)| (p.to_string(), v.to_string()))
                .collect();
            out.insert(container.to_string(), pairs);
        }
    }
    Ok(out)
}

/// The names of the pod's empty-dir volumes: its own masks and the one Agones adds over the
/// game-server container's token path.
fn empty_dirs(cluster: &Cluster, pod: &str) -> Result<BTreeSet<String>, String> {
    let rows = cluster.field(
        "pod",
        pod,
        "{range .spec.volumes[*]}{.name}{\"\\t\"}{.emptyDir}{\"\\n\"}{end}",
    )?;
    Ok(rows
        .lines()
        .filter_map(|row| row.split_once('\t'))
        .filter(|(_, dir)| !dir.trim().is_empty())
        .map(|(name, _)| name.to_string())
        .collect())
}

/// The pod's rules for TRAN-43: the gateway mounts its TLS pair and the empty token mask only;
/// the server never mounts the gateway's pair; every container but Agones's sidecar has an
/// empty dir over the service-account path (the server's is Agones's own, `empty`).
pub fn check_mounts(
    mounts: &BTreeMap<String, Vec<(String, String)>>,
    empty: &BTreeSet<String>,
) -> Result<(), String> {
    let mut problems = Vec::new();
    let Some(gateway) = mounts.get("gateway") else {
        return Err("the pod has no gateway container".into());
    };
    for (path, volume) in gateway {
        if volume != "gateway-tls" && volume != "no-token" {
            problems.push(format!("the gateway mounts {volume} at {path}"));
        }
    }
    if let Some(server) = mounts.get("server")
        && let Some((path, _)) = server.iter().find(|(_, v)| v.starts_with("gateway-"))
    {
        problems.push(format!("the server mounts the gateway's pair at {path}"));
    }
    for (container, list) in mounts {
        if container == AGONES_SIDECAR {
            continue;
        }
        // Nothing but an empty dir under the token path either (review C6).
        for (path, volume) in list {
            if path.starts_with(TOKEN_DIR) && !empty.contains(volume) {
                problems.push(format!(
                    "container {container} mounts {volume}, not an empty dir, at {path}"
                ));
            }
        }
        if !list
            .iter()
            .any(|(p, v)| p.trim_end_matches('/') == TOKEN_DIR && empty.contains(v))
        {
            problems.push(format!(
                "container {container} has no empty dir over {TOKEN_DIR}"
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n  "))
    }
}

/// The needles for a PEM private key (review C3): every body line of 32 characters or more, and
/// the hex of an EC key's private scalar (the 32 bytes after `02 01 01 04 20`, ECPrivateKey's
/// version and the scalar's octet-string header).
pub fn key_needles(pem: &str) -> Result<Vec<String>, String> {
    let body: Vec<&str> = pem
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("-----"))
        .collect();
    let mut needles: Vec<String> = body
        .iter()
        .filter(|l| l.len() >= 32)
        .map(|l| (*l).to_string())
        .collect();
    let der = crate::web::base64_decode(&body.concat()).ok_or("the key is not base64 PEM")?;
    let header = [0x02, 0x01, 0x01, 0x04, 0x20];
    let at = der
        .windows(header.len())
        .position(|w| w == header)
        .ok_or("the key holds no EC private scalar")?;
    let scalar = der
        .get(at + header.len()..at + header.len() + 32)
        .ok_or("the key's scalar is cut short")?;
    needles.push(hex(scalar));
    if needles.len() < 2 {
        return Err("the key's PEM body has no line to search for".into());
    }
    Ok(needles)
}

/// What a passing cluster run measured.
pub struct ClusterRun {
    pub connect_ms: u128,
    pub image: String,
    pub open_files: String,
    /// Each log searched and its size in bytes.
    pub searched: Vec<(String, usize)>,
}

impl ClusterRun {
    pub fn last_line(&self) -> String {
        format!(
            "web net cluster ok: the page joined an Agones-allocated fixture through its gateway (image sha256:{}) in {} ms, relayed from the relay source with no relay fault, and the session ended and released the server; gateway {}; no token, session key or TLS key in {} bytes of logs ({})",
            self.image,
            self.connect_ms,
            self.open_files,
            self.searched.iter().map(|(_, n)| n).sum::<usize>(),
            self.searched
                .iter()
                .map(|(log, n)| format!("{log} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Runs the cluster check; `out` keeps the site, the page's console and every log it searched.
pub fn run(engine: &Path, out: &Path) -> Result<ClusterRun, String> {
    let cluster = Cluster::load()?;
    leaf_fresh(
        cluster
            .get("gateway_issued")?
            .parse()
            .map_err(|_| "cluster.env's gateway_issued is not a number")?,
        now_s(),
    )?;
    let region = cluster.get("gateway_region")?.to_string();
    let relay_source = cluster.get("relay_source")?.to_string();
    let origin = cluster.get("web_origin")?.to_string();
    let page_port: u16 = origin
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .ok_or("cluster.env's web_origin names no port")?;
    let hash = cluster.get("gateway_sha256")?.to_string();
    let gateway_image = cluster.get("gateway_image")?.to_string();

    let target = crate::target_guard::target_dir(engine);
    let site = out.join("site");
    crate::web::run(
        engine,
        &crate::web::Args {
            manifest_path: engine.join(crate::web_net::FIXTURE_NET),
            out: site.clone(),
            debug_assertions: true,
            ..crate::web::Args::default()
        },
    )?;
    println!("== web net cluster: the online services (tools)");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "-q", "-p", "euc_online_svc", "--features", "tools"])
        .args(["--bin", "online-accounts"])
        .current_dir(engine)
        .status()
        .map_err(|e| format!("could not start cargo: {e}"))?;
    if !built.success() {
        return Err("web net cluster: building online-accounts failed".into());
    }

    // The services, as tests/cluster.rs starts them; the dev sign-in key lives in a folder
    // removed on every exit.
    let scratch = std::env::temp_dir().join(format!("euc-web-net-cluster-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _scratch = Scratch(scratch.clone());
    let dev_key_path = scratch.join("dev.key");
    let dev_key = DevKey::create(&dev_key_path).map_err(|e| format!("dev key: {e:?}"))?;
    let mut services_cmd = Command::new(target.join("debug").join("online-accounts"));
    services_cmd.args([
        "--listen",
        "127.0.0.1:0",
        "--health",
        "127.0.0.1:0",
        "--dev-auth",
    ]);
    services_cmd.arg("--dev-key").arg(&dev_key_path);
    for (flag, key) in [
        ("--token-key-file", "token_key"),
        ("--join-key-file", "join_key"),
        ("--protocol-id", "protocol"),
        ("--fleet-api", "api"),
        ("--fleet-namespace", "namespace"),
        ("--fleet-name", "fleet"),
        ("--fleet-image", "image"),
    ] {
        services_cmd.args([flag, cluster.get(key)?]);
    }
    services_cmd.args(["--fleet", "agones"]);
    for region in cluster.get("regions")?.split(' ') {
        services_cmd.args(["--region", region]);
    }
    let mut services = Proc::start("online-accounts", services_cmd)?;
    let listening = services.wait_for("listening on ", Duration::from_secs(30))?;
    let port: u16 = listening
        .split(',')
        .next()
        .and_then(|a| a.trim().parse::<SocketAddr>().ok())
        .map(|a| a.port())
        .ok_or_else(|| format!("online-accounts said {listening:?}"))?;

    let (front, driver, connector) = grpc_web(GrpcWebEndpoint::plain_loopback("127.0.0.1", port))
        .map_err(|e| format!("grpc-web: {e:?}"))?;
    let mut player = Player {
        client: OnlineClient::new(front),
        io: (driver, connector),
    };
    let token = PlatformToken {
        platform: "dev".into(),
        token: sign_in_token(&dev_key, "web-net-cluster", now_s() + 60)
            .map_err(|e| format!("sign-in token: {e:?}"))?,
    };
    let call = player.client.login(token).map_err(|e| format!("{e:?}"))?;
    player.wait(call)?;
    let call = player.client.create_party().map_err(|e| format!("{e:?}"))?;
    player.wait(call)?;
    let call = player
        .client
        .create_private_session_in(ModeId(1), &RegionId(region.clone()))
        .map_err(|e| format!("{e:?}"))?;
    let session = player.wait(call)?.id;
    let allocation = player.join_web(session)?;
    let master = JoinKey::read(Path::new(cluster.get("join_key")?), JOIN_KEY_ID)
        .map_err(|e| format!("join key: {e:?}"))?;
    let session_key = master.session_key(session).annotation_hex();

    // The allocated server, its gateway's URL, image and mounts.
    let pod = cluster
        .allocated_for(session)?
        .ok_or("no Allocated game server carries the session")?;
    let address = cluster.field("gameserver", &pod, "{.status.address}")?;
    let gateway_port = cluster.field(
        "gameserver",
        &pod,
        "{.status.ports[?(@.name==\"gateway\")].port}",
    )?;
    let want_url = format!("https://{address}:{gateway_port}{GATEWAY_PATH}");
    let url = allocation
        .web_gateway
        .clone()
        .ok_or("the allocation carries no web_gateway")?;
    if url != want_url {
        return Err(format!(
            "the allocation's web_gateway is {url}, not the GameServer's {want_url}"
        ));
    }
    let image_id = cluster.field(
        "pod",
        &pod,
        "{.status.containerStatuses[?(@.name==\"gateway\")].imageID}",
    )?;
    if !image_id.ends_with(&format!("@sha256:{gateway_image}")) {
        return Err(format!(
            "the gateway runs {image_id}, not sha256:{gateway_image}"
        ));
    }
    check_mounts(&mounts(&cluster, &pod)?, &empty_dirs(&cluster, &pod)?)?;
    let mut server_log = cluster.follow(&pod, "server", "fixture log")?;
    let mut gateway_log = cluster.follow(&pod, "gateway", "gateway log")?;
    let mut sidecar_log = cluster.follow(&pod, AGONES_SIDECAR, "sidecar log")?;
    println!("== web net cluster: server {pod} in {region}, gateway {url} (sha-256 {hash}), page {origin}");

    let index = site.join("index.html");
    fs::write(
        &index,
        crate::web::page_with("web_net", Some((&url, std::slice::from_ref(&hash)))),
    )
    .map_err(|e| format!("{}: {e}", index.display()))?;
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, page_port)))
        .map_err(|e| format!("could not serve the page on {origin}: {e}"))?;
    let root = site.clone();
    std::thread::spawn(move || listen(&listener, &root, false));

    let token_hex = hex(&encode_token(&allocation)?);
    let exe = crate::cdp::find_chromium().ok_or("no Chromium: set CHROME or install one")?;
    let browser = crate::cdp::Browser::launch(&exe, (640, 480), &[])?;
    if let Some(bad) = browser
        .args()
        .iter()
        .find(|a| FORBIDDEN_SWITCHES.iter().any(|f| a.starts_with(f)))
    {
        return Err(format!(
            "web net cluster: the browser was launched with {bad}"
        ));
    }
    let mut page = browser.page()?;
    for domain in ["Runtime.enable", "Log.enable", "Page.enable"] {
        page.call(domain, serde_json::json!({}))?;
    }
    let started = Instant::now();
    page.call(
        "Page.navigate",
        serde_json::json!({ "url": format!("{origin}/#fleet-token={token_hex}") }),
    )?;
    let wait = "new Promise((ok) => setTimeout(() => ok(0), 250))";
    let has = |lines: &[String], prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
    let mut connect_ms = 0;
    let mut restarts = String::new();
    loop {
        for p in [
            &mut services,
            &mut server_log,
            &mut gateway_log,
            &mut sidecar_log,
        ] {
            p.drain();
        }
        let lines = console_lines(&page.events);
        if has(&lines, FAILED_LINE) || !page_errors(&page.events).is_empty() {
            break;
        }
        if connect_ms == 0 && has(&lines, CONNECTED_LINE) {
            connect_ms = started.elapsed().as_millis();
            println!("web net cluster: connected after {connect_ms} ms");
            restarts = cluster.field(
                "pod",
                &pod,
                "{.status.containerStatuses[?(@.name==\"gateway\")].restartCount}",
            )?;
        }
        if has(&lines, CLOSED_LINE) {
            break;
        }
        if (connect_ms == 0 && started.elapsed() > CONNECT_LIMIT)
            || started.elapsed() > CONNECT_LIMIT + CLOSE_LIMIT
        {
            break;
        }
        evaluate(&mut page, wait)?;
    }
    let lines = console_lines(&page.events);
    let errors = page_errors(&page.events);
    drop(page);
    drop(browser);

    // The fixture ends its session when its one player leaves, and Agones removes the server;
    // the followers end with their containers (the gateway prints its stats on SIGTERM).
    let mut released = false;
    let give_up = Instant::now() + STEP;
    while Instant::now() < give_up {
        if cluster.allocated_for(session)?.is_none() {
            released = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    for p in [&mut server_log, &mut gateway_log, &mut sidecar_log] {
        p.wait_exit(Duration::from_secs(30), true);
    }
    services.stop(Duration::from_secs(5));
    let mut agones = Vec::new();
    for role in ["controller", "extensions"] {
        agones.push(cluster.kubectl_in(
            "agones-system",
            &[
                "logs",
                "-l",
                &format!("agones.dev/role={role}"),
                "--all-containers",
                "--tail=-1",
                "--max-log-requests",
                "10",
            ],
        )?);
    }
    let [agones_controller, agones_extensions] =
        <[String; 2]>::try_from(agones).map_err(|_| "two Agones logs")?;

    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let write = |name: &str, text: &str| fs::write(out.join(name), text);
    let joined = |v: &[String]| v.join("\n") + "\n";
    for (name, text) in [
        ("console.log", joined(&lines)),
        ("services.log", joined(&services.log)),
        ("server.log", joined(&server_log.log)),
        ("gateway.log", joined(&gateway_log.log)),
        ("sidecar.log", joined(&sidecar_log.log)),
        ("agones-controller.log", agones_controller.clone()),
        ("agones-extensions.log", agones_extensions.clone()),
    ] {
        write(name, &text).map_err(|e| format!("{name}: {e}"))?;
    }
    let key_needles = key_needles(
        &fs::read_to_string(Path::new(cluster.get("keys_dir")?).join("gateway.key"))
            .map_err(|e| format!("the gateway's key: {e}"))?,
    )?;
    let mut problems = Vec::new();
    let logs = [
        ("console", joined(&lines)),
        ("services", joined(&services.log)),
        ("fixture", joined(&server_log.log)),
        ("gateway", joined(&gateway_log.log)),
        ("sidecar", joined(&sidecar_log.log)),
        ("Agones controller", agones_controller),
        ("Agones extensions", agones_extensions),
    ];
    let log_refs: Vec<(&str, &str)> = logs.iter().map(|(n, t)| (*n, t.as_str())).collect();
    let searched = log_refs
        .iter()
        .map(|(log, t)| ((*log).to_string(), t.len()))
        .collect();
    let public = &allocation.token.public;
    let mut needles = vec![
        ("the connect token", token_hex.clone()),
        ("the session's join key", session_key.clone()),
        (
            "the token's client-to-server key",
            hex(&public.client_to_server_key.0),
        ),
        (
            "the token's server-to-client key",
            hex(&public.server_to_client_key.0),
        ),
    ];
    needles.extend(
        key_needles
            .into_iter()
            .map(|n| ("the gateway's TLS key", n)),
    );
    if let Err(why) = check_secrets(&log_refs, &needles) {
        problems.push(why);
    }
    if let Err(why) = crate::web_net::check_not_in(out, &token_hex) {
        problems.push(why);
    }
    if let Err(why) = judge(
        &lines,
        &errors,
        &server_log.log,
        &gateway_log.log,
        &relay_source,
    ) {
        problems.push(why);
    }
    if connect_ms == 0 {
        problems.push(format!(
            "the page did not connect within {} s",
            CONNECT_LIMIT.as_secs()
        ));
    }
    if restarts.trim() != "0" {
        problems.push(format!("the gateway's restartCount is {restarts:?}, not 0"));
    }
    if !released {
        problems.push("Agones never removed the server after the session ended".into());
    }
    if !problems.is_empty() {
        return Err(format!(
            "web net cluster failed:\n  {}\n  logs: {}",
            problems.join("\n  "),
            out.display()
        ));
    }
    let open_files = gateway_log
        .log
        .iter()
        .find_map(|l| l.split_once("open files: ").map(|(_, r)| r.to_string()))
        .unwrap_or_default();
    let _ = &cluster.dir;
    Ok(ClusterRun {
        connect_ms,
        image: gateway_image,
        open_files,
        searched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_ok() -> Vec<String> {
        [
            "euc: net open max_datagram=1232",
            "euc: net connected",
            "euc: net closed",
        ]
        .map(String::from)
        .to_vec()
    }

    fn server_ok() -> Vec<String> {
        [
            "fleet_fixture: ready",
            "fleet_fixture: admitted a player peer=172.18.0.1:51000 remote=127.0.0.13:42000",
            "fleet_fixture: counters connections_opened=1 relay_frames=40 relay_untrusted=0 relay_malformed=0 relay_peer_changed=0",
        ]
        .map(String::from)
        .to_vec()
    }

    fn gateway_ok() -> Vec<String> {
        [
            "INFO euc_webtransport_gw: open files: soft 1024 before, 1088 after, hard 524288, need 1088, raised",
            "INFO euc_webtransport_gw: listening on 0.0.0.0:4433",
            "euc-webtransport-gw stats: sessions_opened=1 sessions_closed=1 datagrams_up=40 datagrams_down=40 datagrams_dropped=0 datagrams_shed=0 forbidden_origin=0 refused_datagram_size=0 ports_quarantined=0 ports_held=0",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn a_clean_cluster_run_passes() {
        judge(&page_ok(), &[], &server_ok(), &gateway_ok(), "127.0.0.13").unwrap();
    }

    #[test]
    fn each_cluster_failure_is_named() {
        let mut server = server_ok();
        server[1] = server[1].replace("127.0.0.13", "172.18.0.1");
        server[2] = server[2].replace("relay_untrusted=0", "relay_untrusted=3");
        let mut gateway = gateway_ok();
        gateway[0] = gateway[0].replace("1088 after", "1024 after");
        gateway[2] = gateway[2].replace("refused_datagram_size=0", "refused_datagram_size=2");
        let mut page = page_ok();
        page.pop();
        let err = judge(&page, &[], &server, &gateway, "127.0.0.13").unwrap_err();
        for want in [
            "did not log closed",
            "not the relay source",
            "relay_untrusted=3",
            "below 1088",
            "refused_datagram_size=2",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        let err = judge(&page_ok(), &[], &[], &[], "127.0.0.13").unwrap_err();
        for want in [
            "admitted 0 players",
            "no counters",
            "no open-files line",
            "no listening line",
            "no stats",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
    }

    #[test]
    fn a_secret_in_any_log_is_named() {
        let logs = [("gateway", "x ABCDEF01 y"), ("fixture", "clean")];
        let err = check_secrets(&logs, &[("the key", "abcdef01".into())]).unwrap_err();
        assert!(err.contains("the gateway log holds the key"), "{err}");
        assert!(check_secrets(&logs, &[("the key", "0123".into())]).is_ok());
        // A log that matched nothing is refused, not searched vacuously.
        let err = check_secrets(&[("Agones controller", "")], &[("k", "ab".into())]).unwrap_err();
        assert!(err.contains("the Agones controller log is empty"), "{err}");
        // One session key alone, and one line of the TLS key, are each caught.
        let c2s = hex(&[0x5a; 32]);
        let logs = [("gateway", format!("relay key {c2s} set"))];
        let refs: Vec<(&str, &str)> = logs.iter().map(|(n, t)| (*n, t.as_str())).collect();
        let err =
            check_secrets(&refs, &[("the token's client-to-server key", c2s.clone())]).unwrap_err();
        assert!(err.contains("client-to-server key"), "{err}");
    }

    /// Review C3: a P-256 PKCS#8 key gives every long body line and its scalar's hex.
    #[test]
    fn the_tls_key_needles_are_its_lines_and_its_scalar() {
        let pem = "-----BEGIN PRIVATE KEY-----\n\
                   MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgAQIDBAUGBwgJCgsM\n\
                   DQ4PEBESExQVFhcYGRobHB0eHyChRANCAAQFBgcICQoLDA0ODxAREhMUFRYXGBka\n\
                   GxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+P0BBQkNE\n\
                   -----END PRIVATE KEY-----\n";
        let needles = key_needles(pem).unwrap();
        assert_eq!(needles.len(), 4, "{needles:?}");
        let scalar: Vec<u8> = (1..=32).collect();
        assert_eq!(needles[3], hex(&scalar));
        let leak = format!("log: {}", needles[1]);
        let refs = [("gateway", leak.as_str())];
        let named: Vec<(&str, String)> = needles
            .iter()
            .map(|n| ("the gateway's TLS key", n.clone()))
            .collect();
        assert!(check_secrets(&refs, &named)
            .unwrap_err()
            .contains("TLS key"));
        assert!(
            key_needles("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n").is_err()
        );
    }

    #[test]
    fn the_pod_keeps_the_gateway_from_the_token_key_and_every_container_masked() {
        let mount = |p: &str, v: &str| (p.to_string(), v.to_string());
        let mut pod = BTreeMap::from([
            (
                "server".to_string(),
                vec![
                    mount("/run/euc/token-key", "keys"),
                    mount(TOKEN_DIR, "empty"),
                ],
            ),
            (
                "gateway".to_string(),
                vec![
                    mount("/run/euc/tls", "gateway-tls"),
                    mount(TOKEN_DIR, "no-token"),
                ],
            ),
            (AGONES_SIDECAR.to_string(), vec![]),
        ]);
        let empty = BTreeSet::from(["keys", "no-token", "gateway-tls", "empty"].map(String::from));
        check_mounts(&pod, &empty).unwrap();
        pod.get_mut("gateway")
            .unwrap()
            .push(mount("/run/euc/token-key", "keys"));
        pod.get_mut("server")
            .unwrap()
            .push(mount("/run/euc/tls", "gateway-tls"));
        pod.insert("key".into(), vec![]);
        pod.insert("copier".into(), vec![mount(TOKEN_DIR, "token-secret")]);
        pod.insert(
            "masked".into(),
            vec![
                mount(TOKEN_DIR, "no-token"),
                mount(&format!("{TOKEN_DIR}/token"), "token-secret"),
            ],
        );
        let err = check_mounts(&pod, &empty).unwrap_err();
        for want in [
            "the gateway mounts keys",
            "the server mounts the gateway's pair",
            "container key has no empty dir",
            "container copier has no empty dir",
            "container masked mounts token-secret, not an empty dir",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
    }

    #[test]
    fn the_leaf_is_refused_near_its_end() {
        assert!(leaf_fresh(0, 3600).is_ok());
        let err = leaf_fresh(0, LEAF_VALID_S).unwrap_err();
        assert!(err.contains("re-run up.sh"), "{err}");
    }

    #[test]
    fn the_env_file_reads() {
        let env = parse_env("a=1\nweb_origin=http://127.0.0.1:47811\nnot a pair\n");
        assert_eq!(env["web_origin"], "http://127.0.0.1:47811");
        assert_eq!(env.len(), 2);
    }
}
