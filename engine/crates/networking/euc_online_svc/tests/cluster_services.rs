//! ONLN-18 on the local kind cluster (`cluster/up.sh`): the services themselves run in the
//! cluster, in namespace euc-online, serve gRPC over TLS from the local CA, and sign in to the
//! Kubernetes API with their own projected service-account token
//! (reviews/onln18-plan-review.md, C13 to C18, and its addendum, D1 to D8).
//!
//! The tests are ignored: they need the cluster. `EUC_ONLINE_CLUSTER` names up.sh's `.out`
//! folder; run with `--ignored` and no cluster, they fail, never pass. They run in name order
//! with `--test-threads 1`: `c_` rotates the certificate the earlier tests check, and `d_`
//! applies the NetworkPolicy. They never print a game server, an allocation, a token or a key;
//! they print each Job's and the services' log for run.sh's greps.
#![cfg(feature = "tools")]
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use euc_online::grpc_web::{encode_request, host_header, ResponseReader};
use euc_online::{OnlineError, StatusCode};
use euc_tls::{AsyncTlsClient, AsyncTlsStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const NOT_UP: &str =
    "EUC_ONLINE_CLUSTER is not set: run cluster/up.sh and point it at cluster/.out";
/// How long a step on the cluster may take.
const STEP: Duration = Duration::from_secs(120);
/// The audience no Kubernetes API accepts (D5).
const WRONG_AUDIENCE: &str = "euc-not-the-api";
/// D1's line once the API answered the self-check: 404, as no game server has the self-check's
/// name.
const READY_LINE: &str = "online-accounts: fleet API self-check: ready (HTTP 404)";

/// What up.sh wrote to `cluster.env`.
struct Cluster {
    env: BTreeMap<String, String>,
}

impl Cluster {
    fn load() -> Self {
        let dir = std::env::var("EUC_ONLINE_CLUSTER").expect(NOT_UP);
        let text = std::fs::read_to_string(Path::new(&dir).join("cluster.env"))
            .unwrap_or_else(|e| panic!("{dir}/cluster.env: {e}; is the cluster up?"));
        let env = text
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let cluster = Self { env };
        let nodes = cluster.kubectl("default", &["get", "nodes", "-o", "name"]);
        assert!(nodes.contains("node/"), "the cluster is not reachable");
        cluster
    }

    fn get(&self, key: &str) -> &str {
        self.env
            .get(key)
            .unwrap_or_else(|| panic!("cluster.env has no {key}"))
    }

    fn svc(&self) -> &str {
        self.get("svc_namespace")
    }

    /// kubectl in `namespace`: whether it succeeded, its stdout and its stderr.
    fn try_kubectl(
        &self,
        namespace: &str,
        args: &[&str],
        stdin: Option<&str>,
    ) -> (bool, String, String) {
        let mut child = Command::new(self.get("kubectl"))
            .env("KUBECONFIG", self.get("kubeconfig"))
            .args(["-n", namespace])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("kubectl runs");
        let mut input = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            input.write_all(text.as_bytes()).unwrap();
        }
        drop(input);
        let out = child.wait_with_output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// kubectl in `namespace`; panics on failure with its stderr only.
    fn kubectl(&self, namespace: &str, args: &[&str]) -> String {
        let (ok, out, err) = self.try_kubectl(namespace, args, None);
        assert!(ok, "kubectl {}: {err}", args.first().unwrap_or(&""));
        out
    }

    fn apply(&self, namespace: &str, yaml: &str) {
        let (ok, _, err) = self.try_kubectl(namespace, &["apply", "-f", "-"], Some(yaml));
        assert!(ok, "kubectl apply: {err}");
    }

    /// The services' address on the node, as the host dials it.
    fn services(&self) -> SocketAddr {
        self.get("services").parse().unwrap()
    }

    fn ca(&self) -> Vec<u8> {
        std::fs::read(self.get("ca")).unwrap()
    }

    fn regions(&self) -> Vec<String> {
        self.get("regions")
            .split(' ')
            .map(|r| r.split_once('=').unwrap().0.to_string())
            .collect()
    }

    /// The one running services pod.
    fn services_pod(&self) -> String {
        self.kubectl(
            self.svc(),
            &[
                "get",
                "pods",
                "-l",
                "app=euc-online-services",
                "--field-selector",
                "status.phase=Running",
                "-o",
                "jsonpath={.items[0].metadata.name}",
            ],
        )
    }

    fn services_log(&self) -> String {
        self.kubectl(
            self.svc(),
            &["logs", "deployment/euc-online-services", "--all-containers"],
        )
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let give_up = Instant::now() + STEP;
    while !ok() {
        assert!(
            Instant::now() < give_up,
            "{what} did not happen within {STEP:?}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Opens TLS to the services' NodePort, trusting only the local CA and checking the node's
/// address against the certificate's IP addresses.
async fn tls(cluster: &Cluster) -> Result<AsyncTlsStream, String> {
    let addr = cluster.services();
    let tcp = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::TcpStream::connect(addr),
    )
    .await
    .map_err(|_| "the connection timed out".to_string())?
    .map_err(|e| e.to_string())?;
    let client = AsyncTlsClient::new(&cluster.ca(), &[b"http/1.1"]).unwrap();
    tokio::time::timeout(
        Duration::from_secs(10),
        client.connect(&addr.ip().to_string(), tcp),
    )
    .await
    .map_err(|_| "the handshake timed out".to_string())?
    .map_err(|e| e.to_string())
}

/// The certificate a new connection sees, by fingerprint.
fn fingerprint(cluster: &Cluster) -> Result<String, String> {
    runtime().block_on(async {
        let tls = tls(cluster).await?;
        Ok(tls
            .peer_cert_info()
            .expect("a client stream")
            .fingerprint_hex())
    })
}

/// One gRPC-Web Login over TLS with an empty request: the services answer it with a gRPC
/// status, which shows the gRPC listener is the one behind the TLS.
fn login_status(cluster: &Cluster) -> StatusCode {
    runtime().block_on(async {
        let mut tls = tls(cluster).await.unwrap();
        let addr = cluster.services();
        let request = encode_request(
            euc_online::wire::accounts::LOGIN,
            &host_header(&addr.ip().to_string(), addr.port()),
            None,
            Duration::from_secs(10),
            &[],
        );
        tls.write_all(&request).await.unwrap();
        let mut reader = ResponseReader::new();
        let mut buf = [0u8; 4096];
        let reply = loop {
            let n = tokio::time::timeout(Duration::from_secs(10), tls.read(&mut buf))
                .await
                .expect("the reply timed out")
                .unwrap();
            if n == 0 {
                break reader.finish(true).unwrap();
            }
            if let Some(reply) = reader.feed(&buf[..n]).unwrap() {
                break reply;
            }
        };
        match reply.result {
            Err(OnlineError::Status { code, .. }) => code,
            other => panic!("an empty Login was answered {other:?}"),
        }
    })
}

/// Sends a plain HTTP/1.1 request to the TLS port; returns what came back.
fn plain_reply(cluster: &Cluster) -> Vec<u8> {
    use std::io::Read;
    let mut tcp =
        std::net::TcpStream::connect_timeout(&cluster.services(), Duration::from_secs(10)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    tcp.write_all(b"POST /euc.online.v1.Accounts/Login HTTP/1.1\r\nhost: services\r\ncontent-type: application/grpc-web+proto\r\ncontent-length: 5\r\n\r\n\0\0\0\0\0")
        .unwrap();
    let mut reply = Vec::new();
    let _ = tcp.read_to_end(&mut reply);
    reply
}

/// The projected volume's sources for a probe Job, as YAML list items: the token (with
/// `audience` when given, none when `token` is false) and `ca.crt` from `ca_map`.
fn sources(token: bool, audience: Option<&str>, ca_map: &str) -> String {
    let pad = "          ";
    let mut out = String::new();
    if token {
        out += &format!(
            "{pad}- serviceAccountToken:\n{pad}    path: token\n{pad}    expirationSeconds: 3600\n"
        );
        if let Some(audience) = audience {
            out += &format!("{pad}    audience: {audience}\n");
        }
    }
    out += &format!(
        "{pad}- configMap:\n{pad}    name: {ca_map}\n{pad}    items:\n{pad}    - key: ca.crt\n{pad}      path: ca.crt"
    );
    out
}

/// A finished Job: whether it succeeded, and its log.
struct JobRun {
    succeeded: bool,
    log: String,
}

/// Renders probe-job.yaml.in, applies it, waits for it to finish, prints its log under its
/// name for run.sh's greps, and deletes it.
fn run_job(cluster: &Cluster, name: &str, account: &str, args: &[&str], sources: &str) -> JobRun {
    let template =
        std::fs::read_to_string(Path::new(cluster.get("manifests")).join("probe-job.yaml.in"))
            .unwrap()
            .lines()
            // The header comment names the placeholders too.
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
    let args = args
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let yaml = template
        .replace("@NAME@", name)
        .replace("@SA@", account)
        .replace("@IMAGE@", cluster.get("probe_image"))
        .replace("@ARGS@", &args)
        .replace("@SOURCES@", sources);
    cluster.apply(cluster.svc(), &yaml);
    finish_job(cluster, name)
}

fn finish_job(cluster: &Cluster, name: &str) -> JobRun {
    let svc = cluster.svc();
    let mut succeeded = false;
    eventually(&format!("job {name} finishing"), || {
        let status = cluster.kubectl(
            svc,
            &[
                "get",
                "job",
                name,
                "-o",
                "jsonpath={.status.succeeded} {.status.failed}",
            ],
        );
        let mut cols = status.split(' ');
        let ok = cols.next().unwrap_or("") == "1";
        let failed = cols.next().unwrap_or("") == "1";
        succeeded = ok;
        ok || failed
    });
    let log = cluster.kubectl(svc, &["logs", &format!("job/{name}"), "--all-containers"]);
    for line in log.lines() {
        println!("job {name}: {line}");
    }
    cluster.kubectl(svc, &["delete", "job", name, "--wait=true"]);
    JobRun { succeeded, log }
}

/// D1, C13: the services started only once the API answered their self-check, report it on
/// /healthz, and only their container holds the projected token.
#[test]
#[ignore = "needs the kind cluster: cluster/up.sh"]
fn a_the_services_start_after_the_fleet_api_self_check() {
    let cluster = Cluster::load();
    let log = cluster.services_log();
    for line in log.lines() {
        println!("services: {line}");
    }
    assert!(
        log.contains(READY_LINE),
        "no ready line in the services' log"
    );
    let pod = cluster.services_pod();
    let health = cluster.kubectl(
        "default",
        &[
            "get",
            "--raw",
            &format!(
                "/api/v1/namespaces/{}/pods/{pod}:50052/proxy/healthz",
                cluster.svc()
            ),
        ],
    );
    println!("healthz: {}", health.replace('\n', " | "));
    assert!(health.contains("fleet_api: ok"), "{health}");

    // C13: the pod and its account mount no token; the services container alone mounts the
    // projected volume, and the init step mounts an empty folder over the token's path.
    let spec = |path: &str| {
        cluster.kubectl(
            cluster.svc(),
            &["get", "pod", &pod, "-o", &format!("jsonpath={path}")],
        )
    };
    assert_eq!(spec("{.spec.automountServiceAccountToken}"), "false");
    let account = cluster.kubectl(
        cluster.svc(),
        &[
            "get",
            "serviceaccount",
            "euc-online-services",
            "-o",
            "jsonpath={.automountServiceAccountToken}",
        ],
    );
    assert_eq!(account, "false");
    let mounts = spec(
        "{range .spec.initContainers[*]}{.name}={range .volumeMounts[*]}{.name},{end};{end}{range .spec.containers[*]}{.name}={range .volumeMounts[*]}{.name},{end};{end}",
    );
    println!("mounts: {mounts}");
    let holders: Vec<&str> = mounts
        .split(';')
        .filter(|c| c.contains("service-account,"))
        .map(|c| c.split('=').next().unwrap())
        .collect();
    assert_eq!(holders, ["services"], "{mounts}");
    let sources = spec(
        "{range .spec.volumes[?(@.name==\"service-account\")].projected.sources[*]}{.serviceAccountToken.expirationSeconds}{.configMap.name};{end}",
    );
    assert_eq!(sources, "3600;kube-root-ca.crt;");
}

/// Leg A: the gRPC port on the node is TLS with the local CA's certificate, and plain HTTP gets
/// no HTTP answer.
#[test]
#[ignore = "needs the kind cluster: cluster/up.sh"]
fn b_the_services_serve_tls_on_the_node_port_and_refuse_plain() {
    let cluster = Cluster::load();
    let seen = fingerprint(&cluster).unwrap();
    println!("TLS on {}: certificate {seen}", cluster.services());
    assert_eq!(seen, cluster.get("tls_fingerprint"));
    let code = login_status(&cluster);
    // Any gRPC status: the reply was the services' own, through TLS.
    println!("an empty Login over TLS: gRPC status {code:?}");
    let reply = plain_reply(&cluster);
    println!(
        "plain HTTP to the TLS port: {} bytes back, HTTP answer: {}",
        reply.len(),
        reply.starts_with(b"HTTP/")
    );
    assert!(!reply.starts_with(b"HTTP/"), "plain HTTP was answered");
}

/// C16: a second leaf from the same CA, put in the Secret, reaches new connections without a
/// restart, by fingerprint.
#[test]
#[ignore = "needs the kind cluster: cluster/up.sh"]
fn c_a_rotated_certificate_reaches_new_connections() {
    let cluster = Cluster::load();
    let before = cluster.services_pod();
    let keys = Path::new(cluster.get("keys_dir"));
    let leaf = keys.join("tls-2");
    let _ = std::fs::remove_file(leaf.with_extension("crt"));
    let _ = std::fs::remove_file(leaf.with_extension("key"));
    let out = Command::new(cluster.get("certs"))
        .args([
            "leaf",
            cluster.get("ca_dir"),
            leaf.to_str().unwrap(),
            &format!("euc-online-services.{}.svc", cluster.svc()),
            cluster.get("node_ip"),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let rotated = stdout
        .lines()
        .find_map(|l| l.strip_prefix("fingerprint "))
        .unwrap()
        .to_string();
    assert_ne!(rotated, cluster.get("tls_fingerprint"));
    let secret = cluster.kubectl(
        cluster.svc(),
        &[
            "create",
            "secret",
            "generic",
            "euc-online-tls",
            &format!(
                "--from-file=tls.crt={}",
                leaf.with_extension("crt").display()
            ),
            &format!(
                "--from-file=tls.key={}",
                leaf.with_extension("key").display()
            ),
            "--dry-run=client",
            "-o",
            "yaml",
        ],
    );
    cluster.apply(cluster.svc(), &secret);
    println!("rotated the Secret to certificate {rotated}");
    let started = Instant::now();
    eventually("a new connection seeing the rotated certificate", || {
        fingerprint(&cluster).is_ok_and(|seen| seen == rotated)
    });
    println!(
        "a new connection sees certificate {rotated} after {:?}",
        started.elapsed()
    );
    assert_eq!(cluster.services_pod(), before, "the services restarted");
    // G5 (#439 review F2): the service logs the rotated certificate itself.
    let log = cluster.services_log();
    let loaded: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("tls certificate loaded"))
        .collect();
    for line in &loaded {
        println!("services: {line}");
    }
    assert!(
        loaded
            .iter()
            .any(|l| l.contains(cluster.get("tls_fingerprint"))),
        "no loaded line for the first certificate"
    );
    assert!(
        loaded.iter().any(|l| l.contains(&rotated)),
        "no loaded line for the rotated certificate"
    );
}

/// A probe pod in `namespace` that opens a TCP connection to the services' cluster address.
fn reach(cluster: &Cluster, namespace: &str, name: &str) -> bool {
    let ip = cluster.kubectl(
        cluster.svc(),
        &[
            "get",
            "service",
            "euc-online-services",
            "-o",
            "jsonpath={.spec.clusterIP}",
        ],
    );
    let yaml = format!(
        "apiVersion: v1\nkind: Pod\nmetadata:\n  name: {name}\n  namespace: {namespace}\nspec:\n  restartPolicy: Never\n  automountServiceAccountToken: false\n  containers:\n  - name: nc\n    image: {}\n    imagePullPolicy: Never\n    command: [\"/bin/sh\", \"-c\", \"nc -z -w 5 {ip} 50051\"]\n",
        cluster.get("init_image")
    );
    cluster.apply(namespace, &yaml);
    let mut phase = String::new();
    eventually(&format!("probe {namespace}/{name} finishing"), || {
        phase = cluster.kubectl(
            namespace,
            &["get", "pod", name, "-o", "jsonpath={.status.phase}"],
        );
        phase == "Succeeded" || phase == "Failed"
    });
    cluster.kubectl(namespace, &["delete", "pod", name, "--wait=true"]);
    let reached = phase == "Succeeded";
    println!(
        "probe from {namespace}: {}",
        if reached { "connected" } else { "refused" }
    );
    reached
}

/// C17: from a namespace the policy will not allow, a control probe connects before the policy
/// and fails after it; from the ingress namespace a probe connects; the host still reaches the
/// NodePort over TLS.
#[test]
#[ignore = "needs the kind cluster: cluster/up.sh"]
fn d_the_network_policy_admits_only_the_ingress_namespace_and_the_node() {
    let cluster = Cluster::load();
    for namespace in ["euc-probe-denied", "euc-ingress"] {
        let (ok, _, err) =
            cluster.try_kubectl("default", &["create", "namespace", namespace], None);
        assert!(ok || err.contains("AlreadyExists"), "{err}");
    }
    assert!(
        reach(&cluster, "euc-probe-denied", "control"),
        "the control probe failed before any policy"
    );
    let policy =
        std::fs::read_to_string(Path::new(cluster.get("manifests")).join("netpol.yaml")).unwrap();
    cluster.apply(cluster.svc(), &policy);
    println!("applied the services' NetworkPolicy");
    let mut attempt = 0;
    eventually("the policy refusing the denied namespace", || {
        attempt += 1;
        !reach(&cluster, "euc-probe-denied", &format!("denied-{attempt}"))
    });
    assert!(
        reach(&cluster, "euc-ingress", "allowed"),
        "the ingress namespace was refused"
    );
    let seen = fingerprint(&cluster).expect("the node still reaches the services over TLS");
    println!(
        "the host still reaches the NodePort over TLS from the host's address: certificate {seen}"
    );
}

/// D2, D3: the probe, as the services' account with the token and CA only, allocates a fixture
/// server and releases it; the allocation's annotations match the probe's session and its key
/// commitment, and no log holds the key.
#[test]
#[ignore = "needs the kind cluster: cluster/up.sh"]
fn e_the_probe_allocates_and_releases_as_the_services_account() {
    let cluster = Cluster::load();
    let namespace = cluster.get("namespace").to_string();
    let image = cluster.get("image").to_string();
    let region = cluster.regions().remove(0);
    let sa_sources = sources(true, None, "kube-root-ca.crt");
    let run = run_job(
        &cluster,
        "euc-probe-allocate",
        "euc-online-services",
        &["allocate", &namespace, "euc-fixture", &image, &region],
        &sa_sources,
    );
    assert!(run.succeeded, "the allocate probe failed");
    let allocate_log = run.log.clone();
    let field = |key: &str| {
        run.log
            .lines()
            .find_map(|l| l.strip_prefix(key).map(str::to_string))
            .unwrap_or_else(|| panic!("no {key} line"))
    };
    let server = field("server ");
    let session = field("session ");
    let commitment = field("key-blake3 ");
    let get = |path: &str| {
        cluster.kubectl(
            &namespace,
            &[
                "get",
                "gameserver",
                &server,
                "-o",
                &format!("jsonpath={path}"),
            ],
        )
    };
    assert_eq!(get("{.status.state}"), "Allocated");
    assert_eq!(
        get("{.metadata.labels.eucalyptus\\.dev/region}"),
        region,
        "allocated outside the region"
    );
    assert_eq!(
        get("{.metadata.annotations.eucalyptus\\.dev/session}"),
        session
    );
    // Read, hashed and dropped: never printed.
    let key = get("{.metadata.annotations.eucalyptus\\.dev/join-key}");
    assert_eq!(key.len(), 64);
    assert_eq!(
        blake3::hash(key.as_bytes()).to_hex().to_string(),
        commitment
    );
    println!("allocated {server} for session {session}; the annotation matches the commitment");
    // F1 (#439 review): run.sh searches the whole run log for this key too, from a 0600 file
    // it reads before down.sh. Never printed.
    write_private(
        &Path::new(cluster.get("keys_dir")).join("probe-join-key"),
        &key,
    );
    // The game server's own logs, read while it is still allocated: the fixture and Agones's
    // sidecar, which handled the annotations.
    let mut logs = vec![
        ("the allocate Job".to_string(), allocate_log),
        (
            format!("{server}'s fixture and sidecar"),
            cluster.kubectl(&namespace, &["logs", &server, "--all-containers"]),
        ),
    ];

    let run = run_job(
        &cluster,
        "euc-probe-release",
        "euc-online-services",
        &["release", &namespace, "euc-fixture", &image, &server],
        &sa_sources,
    );
    assert!(run.succeeded, "the release probe failed");
    assert!(run.log.contains(&format!("released {server}")));
    eventually("the released server leaving Allocated", || {
        let (ok, state, _) = cluster.try_kubectl(
            &namespace,
            &[
                "get",
                "gameserver",
                &server,
                "-o",
                "jsonpath={.status.state}",
            ],
            None,
        );
        !ok || state != "Allocated"
    });
    println!("released {server}");
    logs.push(("the release Job".into(), run.log));
    logs.push(("the services".into(), cluster.services_log()));
    logs.push((
        "Agones's controller and extensions".into(),
        agones_logs(&cluster),
    ));
    let needle = key.to_ascii_lowercase();
    let mut searched = 0;
    for (what, log) in &logs {
        assert!(
            !log.to_ascii_lowercase().contains(&needle),
            "{what}'s log holds the probe's join key"
        );
        searched += log.len();
    }
    println!(
        "no probe join key in the Jobs', the fixture's and its sidecar's, the services' or Agones's logs ({searched} bytes searched)"
    );
}

/// Every Agones controller's and extensions server's log.
fn agones_logs(cluster: &Cluster) -> String {
    let mut text = String::new();
    for role in ["controller", "extensions"] {
        text.push_str(&cluster.kubectl(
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
        ));
    }
    text
}

/// Writes `text` to a new 0600 file at `path`, replacing one left by an earlier run.
fn write_private(path: &Path, text: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

/// D5: each way the sign-in can be wrong is refused, by the probe and by the real image.
#[test]
#[ignore = "needs the kind cluster: cluster/up.sh"]
fn f_a_wrong_sign_in_is_refused() {
    let cluster = Cluster::load();
    let namespace = cluster.get("namespace").to_string();
    let image = cluster.get("image").to_string();
    let region = cluster.regions().remove(0);
    let args = [
        "allocate",
        namespace.as_str(),
        "euc-fixture",
        image.as_str(),
        region.as_str(),
    ];
    let unauthorized = "fleet_probe: the fleet API did not accept the services' service account";
    let cases = [
        // 1. No token in the volume: refused before anything is sent.
        (
            "euc-probe-no-token",
            "euc-online-services",
            sources(false, None, "kube-root-ca.crt"),
            unauthorized,
        ),
        // 2. A token for another audience: the API answers 401.
        (
            "euc-probe-audience",
            "euc-online-services",
            sources(true, Some(WRONG_AUDIENCE), "kube-root-ca.crt"),
            unauthorized,
        ),
        // 3. An account with no Role: the API answers 403.
        (
            "euc-probe-no-role",
            "euc-online-no-role",
            sources(true, None, "kube-root-ca.crt"),
            unauthorized,
        ),
        // 4. The local test CA in place of the cluster's: the API's certificate is refused.
        (
            "euc-probe-wrong-ca",
            "euc-online-services",
            sources(true, None, "euc-test-ca"),
            "fleet_probe: the fleet API's certificate was refused",
        ),
    ];
    for (name, account, sources, expected) in cases {
        let run = run_job(&cluster, name, account, &args, &sources);
        assert!(!run.succeeded, "{name} succeeded");
        assert!(run.log.contains(expected), "{name}: {}", run.log);
        println!("{name}: refused as expected");
    }
    // The audience case reached the API: its refusal is the API's, not the client's.
    let free = cluster.kubectl(
        &namespace,
        &[
            "get",
            "gameservers",
            "-o",
            "jsonpath={range .items[*]}{.status.state}{\"\\n\"}{end}",
        ],
    );
    assert!(
        !free.lines().any(|s| s == "Allocated"),
        "a refused probe allocated"
    );

    // 5. The real image with a token for another audience stops with D1's message.
    let deployment = cluster.kubectl(
        cluster.svc(),
        &["get", "deployment", "euc-online-services", "-o", "json"],
    );
    let deployment: serde_json::Value = serde_json::from_str(&deployment).unwrap();
    let mut pod = deployment["spec"]["template"].clone();
    pod["metadata"]["labels"] = serde_json::json!({ "app": "euc-online-refused" });
    pod["spec"]["restartPolicy"] = "Never".into();
    for container in pod["spec"]["containers"].as_array_mut().unwrap() {
        let c = container.as_object_mut().unwrap();
        c.remove("readinessProbe");
        c.remove("livenessProbe");
    }
    for volume in pod["spec"]["volumes"].as_array_mut().unwrap() {
        if volume["name"] == "service-account" {
            volume["projected"]["sources"][0]["serviceAccountToken"]["audience"] =
                WRONG_AUDIENCE.into();
        }
    }
    let job = serde_json::json!({
        "apiVersion": "batch/v1",
        "kind": "Job",
        "metadata": { "name": "euc-services-wrong-audience", "namespace": cluster.svc() },
        "spec": { "backoffLimit": 0, "ttlSecondsAfterFinished": 600, "template": pod },
    });
    cluster.apply(cluster.svc(), &job.to_string());
    let run = finish_job(&cluster, "euc-services-wrong-audience");
    assert!(
        !run.succeeded,
        "the services started with a wrong-audience token"
    );
    let expected =
        "fleet API self-check: the fleet API did not accept the services' service account";
    assert!(run.log.contains(expected), "{}", run.log);
    println!("the services' image with a wrong-audience token stopped: {expected}");
}
