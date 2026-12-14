//! ONLN-05 on the local kind cluster (`cluster/up.sh`): a private session's first join
//! allocates a fixture server from the PKG-03 image, pinned by digest, in the session's region;
//! the player's join token is admitted; both end paths release the server; and each region's
//! beacon answers and caps one source. Rules: reviews/onln05-expansion-review.md R1, R4 and R5.
//!
//! The tests are ignored: they need the cluster. `EUC_ONLINE_CLUSTER` names up.sh's `.out`
//! folder; run with `--ignored` and no cluster, they fail, never pass (R4.1). They never print a
//! `GameServer` or an allocation, and they check their own captured output, the services' log
//! and the fixtures' logs for every session key's hex (R1.3).
#![cfg(feature = "tools")]
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use euc_online::beacon::{decode_beacon, encode_beacon, BeaconKind};
use euc_online::dev::{sign_in_token, DevKey};
use euc_online::join::{JoinKey, JOIN_KEY_ID};
use euc_online::{
    grpc_web, Call, GrpcWebConnector, GrpcWebDriver, GrpcWebEndpoint, GrpcWebTransport, ModeId,
    OnlineClient, OnlineError, PlatformToken, RegionId, ServerAllocation, SessionId, StatusCode,
};
use euc_transport::{Channel, ChannelLayout, Endpoint, EndpointDesc, NetInstant, TransportEvents};

const NOT_UP: &str =
    "EUC_ONLINE_CLUSTER is not set: run cluster/up.sh and point it at cluster/.out";
/// Where Kubernetes mounts a service-account token.
const TOKEN_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
/// Agones's SDK sidecar, the one container that holds the pod's token.
const AGONES_SIDECAR: &str = "agones-gameserver-sidecar";
/// How long a step on the cluster may take.
const STEP: Duration = Duration::from_secs(60);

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
        // Fails, rather than passes, when the cluster is down.
        let nodes = cluster.kubectl(&["get", "nodes", "-o", "name"]);
        assert!(nodes.contains("node/"), "the cluster is not reachable");
        cluster
    }

    fn get(&self, key: &str) -> &str {
        self.env
            .get(key)
            .unwrap_or_else(|| panic!("cluster.env has no {key}"))
    }

    /// Runs kubectl in the test namespace; panics on failure with its stderr only.
    fn kubectl(&self, args: &[&str]) -> String {
        self.kubectl_in(self.get("namespace"), args)
    }

    /// [`Cluster::kubectl`] in `namespace`.
    fn kubectl_in(&self, namespace: &str, args: &[&str]) -> String {
        let out = Command::new(self.get("kubectl"))
            .env("KUBECONFIG", self.get("kubeconfig"))
            .args(["-n", namespace])
            .args(args)
            .output()
            .expect("kubectl runs");
        assert!(
            out.status.success(),
            "kubectl {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// A game server's field by JSONPath. Never the whole object (R1.3).
    fn game_server(&self, name: &str, path: &str) -> String {
        self.kubectl(&["get", "gameserver", name, "-o", &format!("jsonpath={path}")])
    }

    fn ready_in(&self, region: &str) -> usize {
        self.kubectl(&[
            "get",
            "gameservers",
            "-l",
            &format!("eucalyptus.dev/region={region}"),
            "-o",
            "jsonpath={range .items[*]}{.status.state}{\"\\n\"}{end}",
        ])
        .lines()
        .filter(|s| *s == "Ready")
        .count()
    }

    /// The allocated game server whose session annotation is `session`, if any.
    fn allocated_for(&self, session: SessionId) -> Option<String> {
        let rows = self.kubectl(&[
            "get",
            "gameservers",
            "-o",
            "jsonpath={range .items[*]}{.metadata.name} {.status.state} {.metadata.annotations.eucalyptus\\.dev/session}{\"\\n\"}{end}",
        ]);
        let hex = format!("{:032x}", session.0);
        rows.lines().find_map(|row| {
            let mut cols = row.split(' ');
            let (name, state, s) = (cols.next()?, cols.next()?, cols.next()?);
            (state == "Allocated" && s == hex).then(|| name.to_string())
        })
    }

    fn regions(&self) -> Vec<(String, SocketAddr)> {
        self.get("regions")
            .split(' ')
            .map(|r| {
                let (id, beacon) = r.split_once('=').unwrap();
                (id.to_string(), beacon.parse().unwrap())
            })
            .collect()
    }
}

/// Lines a child wrote, gathered on a thread.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<String>>);

impl Log {
    fn follow(&self, from: impl Read + Send + 'static) {
        let log = self.0.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                let mut l = log.lock().unwrap();
                l.push_str(&line);
                l.push('\n');
            }
        });
    }

    fn text(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

/// The online services, as `online-accounts --fleet agones`, killed when dropped.
struct Services {
    child: Child,
    addr: SocketAddr,
    log: Log,
    key: DevKey,
    dir: PathBuf,
}

impl Services {
    fn start(cluster: &Cluster) -> Self {
        let dir = std::env::temp_dir().join(format!("euc_cluster_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dev_key = dir.join("dev.key");
        let key = DevKey::create(&dev_key).unwrap();
        let mut args: Vec<String> = [
            "--listen",
            "127.0.0.1:0",
            "--health",
            "127.0.0.1:0",
            "--dev-auth",
            "--dev-key",
            dev_key.to_str().unwrap(),
            "--token-key-file",
            cluster.get("token_key"),
            "--join-key-file",
            cluster.get("join_key"),
            "--protocol-id",
            cluster.get("protocol"),
            "--fleet",
            "agones",
            "--fleet-api",
            cluster.get("api"),
            "--fleet-namespace",
            cluster.get("namespace"),
            "--fleet-name",
            cluster.get("fleet"),
            "--fleet-image",
            cluster.get("image"),
        ]
        .map(String::from)
        .to_vec();
        for region in cluster.get("regions").split(' ') {
            args.push("--region".into());
            args.push(region.into());
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_online-accounts"))
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let log = Log::default();
        log.follow(child.stdout.take().unwrap());
        let mut line = String::new();
        let addr = loop {
            line.clear();
            assert!(
                stderr.read_line(&mut line).unwrap() > 0,
                "online-accounts exited: {}",
                log.text()
            );
            log.0.lock().unwrap().push_str(&line);
            if let Some(rest) = line.split("listening on ").nth(1) {
                break rest.split(',').next().unwrap().trim().parse().unwrap();
            }
        };
        log.follow(stderr);
        Self {
            child,
            addr,
            log,
            key,
            dir,
        }
    }

    fn client(&self) -> Player {
        let endpoint = GrpcWebEndpoint::plain_loopback("127.0.0.1", self.addr.port());
        let (front, driver, connector) = grpc_web(endpoint).unwrap();
        Player {
            client: OnlineClient::new(front),
            io: (driver, connector),
        }
    }

    fn token(&self, name: &str) -> PlatformToken {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        PlatformToken {
            platform: "dev".into(),
            token: sign_in_token(&self.key, name, now + 60).unwrap(),
        }
    }
}

impl Drop for Services {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The folder holds the dev sign-in key.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A signed-in client of the services.
struct Player {
    client: OnlineClient<GrpcWebTransport>,
    io: (GrpcWebDriver, GrpcWebConnector),
}

impl Player {
    fn wait<R>(&mut self, mut call: Call<R>) -> Result<R, OnlineError> {
        let give_up = Instant::now() + STEP;
        loop {
            self.io.1.connect(Instant::now());
            self.io.0.drive(Instant::now());
            if let Poll::Ready(result) = self.client.poll(&mut call) {
                return result;
            }
            assert!(
                Instant::now() < give_up,
                "{:?} never finished",
                call.method()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Signs in, makes a party and a private session in `region`.
    fn session_in(services: &Services, name: &str, region: &str) -> (Self, SessionId) {
        let mut p = services.client();
        let call = p.client.login(services.token(name)).unwrap();
        p.wait(call).unwrap();
        let call = p.client.create_party().unwrap();
        p.wait(call).unwrap();
        let call = p
            .client
            .create_private_session_in(ModeId(1), &RegionId(region.into()))
            .unwrap();
        let session = p.wait(call).unwrap();
        assert_eq!(session.region, RegionId(region.into()));
        (p, session.id)
    }

    /// Joins, asking again while the services answer that the server is starting.
    fn join(&mut self, session: SessionId) -> ServerAllocation {
        let give_up = Instant::now() + STEP;
        loop {
            let call = self.client.join_session(session).unwrap();
            match self.wait(call) {
                Ok(allocation) => return allocation,
                Err(OnlineError::Status {
                    code: StatusCode::Unavailable,
                    ..
                }) if Instant::now() < give_up => std::thread::sleep(Duration::from_millis(200)),
                Err(err) => panic!("join: {err:?}"),
            }
        }
    }
}

/// The fixture's channels (examples/fleet_fixture.rs declares the same).
fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .unwrap()
}

/// A transport client connected to the allocated server with the allocation's token.
fn connect(cluster: &Cluster, allocation: &ServerAllocation) -> (Endpoint, TransportEvents) {
    let protocol: u64 = cluster.get("protocol").parse().unwrap();
    let mut player = Endpoint::bind_udp(
        EndpointDesc::client(protocol, layout()),
        SocketAddr::from(([0, 0, 0, 0], 0)),
    )
    .unwrap();
    let mut events = TransportEvents::default();
    player
        .connect(NetInstant::now(), allocation.token.clone())
        .unwrap();
    let give_up = Instant::now() + Duration::from_secs(15);
    loop {
        let now = NetInstant::now();
        player.flush(now).unwrap();
        player.poll(now, &mut events).unwrap();
        if !events.connected.is_empty() {
            return (player, events);
        }
        assert!(
            events.disconnected.is_empty(),
            "the server refused the player: {:?}",
            events.disconnected
        );
        assert!(Instant::now() < give_up, "the player never connected");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let give_up = Instant::now() + STEP;
    while !ok() {
        assert!(Instant::now() < give_up, "{what} never happened");
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Lowercase hex of `bytes`.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Checks one allocation against the cluster: its region, its server's address and image, the
/// key in its annotations, and that the server's container holds no Kubernetes credential.
/// Returns the game server's name and its pod's log.
fn check_allocation(
    cluster: &Cluster,
    master: &JoinKey,
    session: SessionId,
    region: &str,
    allocation: &ServerAllocation,
) -> String {
    let name = cluster
        .allocated_for(session)
        .expect("an Allocated game server carries the session");
    assert_eq!(allocation.region, RegionId(region.into()));
    assert_eq!(
        cluster.game_server(&name, "{.metadata.labels.eucalyptus\\.dev/region}"),
        region
    );
    let address: IpAddr = cluster
        .game_server(&name, "{.status.address}")
        .parse()
        .unwrap();
    let port: u16 = cluster
        .game_server(&name, "{.status.ports[?(@.name==\"game\")].port}")
        .parse()
        .unwrap();
    assert_eq!(allocation.endpoint, SocketAddr::new(address, port));
    // The image the allocation names is the PKG-03 image's manifest digest from
    // images/server.json, and it is the image the pod runs (R5.3).
    let image = cluster.get("image");
    assert_eq!(hex(&allocation.image.0), image);
    let pod_image = cluster.kubectl(&[
        "get",
        "pod",
        &name,
        "-o",
        "jsonpath={.status.containerStatuses[?(@.name==\"server\")].imageID}",
    ]);
    assert!(
        pod_image.ends_with(&format!("@sha256:{image}")),
        "the server runs {pod_image}"
    );
    // The key the fleet delivered is this session's, derived from the master key (R1.1). It is
    // compared, never printed.
    let delivered = cluster.game_server(&name, "{.metadata.annotations.eucalyptus\\.dev/join-key}");
    let expected = master.session_key(session).annotation_hex();
    assert!(
        delivered == expected,
        "the delivered key is not the session's"
    );
    assert_eq!(
        cluster.game_server(
            &name,
            "{.metadata.annotations.eucalyptus\\.dev/join-key-id}"
        ),
        JOIN_KEY_ID.to_string()
    );
    // No credential in any container but Agones's sidecar (R1.5): each one, init containers
    // included, has an empty directory mounted over the service-account path and nothing else
    // under it. The fixture also passed its own check, or it would never have been Ready.
    for list in ["initContainers", "containers"] {
        let rows = cluster.kubectl(&[
            "get",
            "pod",
            &name,
            "-o",
            &format!(
                "jsonpath={{range .spec.{list}[*]}}{{.name}}{{\"\\t\"}}{{range .volumeMounts[*]}}{{.mountPath}}={{.name}}{{\" \"}}{{end}}{{\"\\n\"}}{{end}}"
            ),
        ]);
        for row in rows.lines() {
            let (container, mounts) = row.split_once('\t').unwrap_or((row, ""));
            if container == AGONES_SIDECAR {
                continue;
            }
            let mut masked = false;
            for (path, volume) in mounts.split(' ').filter_map(|m| m.split_once('=')) {
                if !path.starts_with(TOKEN_DIR) {
                    continue;
                }
                let source = cluster.kubectl(&[
                    "get",
                    "pod",
                    &name,
                    "-o",
                    &format!("jsonpath={{.spec.volumes[?(@.name==\"{volume}\")].emptyDir}}"),
                ]);
                assert!(
                    !source.is_empty(),
                    "{path} in container {container} is not an empty dir"
                );
                masked |= path.trim_end_matches('/') == TOKEN_DIR;
            }
            assert!(
                masked,
                "container {container} has no empty dir over {TOKEN_DIR}"
            );
        }
    }
    name
}

fn pod_log(cluster: &Cluster, name: &str) -> String {
    cluster.kubectl(&["logs", name, "-c", "server"])
}

/// The game server pod's logs: the fixture's and Agones's sidecar's, which handled the
/// allocation's annotations.
fn pod_logs(cluster: &Cluster, name: &str) -> String {
    let mut text = pod_log(cluster, name);
    text.push_str(&cluster.kubectl(&["logs", name, "-c", AGONES_SIDECAR]));
    text
}

/// Every Agones controller's and extensions server's log.
fn agones_logs(cluster: &Cluster) -> String {
    let mut text = String::new();
    for role in ["controller", "extensions"] {
        text.push_str(&cluster.kubectl_in(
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

#[test]
#[ignore = "needs the local cluster: cluster/up.sh"]
fn a_first_join_allocates_a_server_that_admits_the_player_and_every_end_releases_it() {
    let cluster = Cluster::load();
    let master = JoinKey::read(Path::new(cluster.get("join_key")), JOIN_KEY_ID).unwrap();
    let services = Services::start(&cluster);
    let regions = cluster.regions();
    assert_eq!(regions.len(), 2);
    let mut keys = Vec::new();
    let mut logs = String::new();

    // Region one: the player leaves, the server ends its own session and shuts down.
    let (a, _) = &regions[0];
    let ready = cluster.ready_in(a);
    let (mut lead, session) = Player::session_in(&services, "cluster-a", a);
    let allocation = lead.join(session);
    keys.push(master.session_key(session).annotation_hex());
    let name = check_allocation(&cluster, &master, session, a, &allocation);
    // A second join is served by the same server, with no new allocation.
    let again = lead.join(session);
    assert_eq!(again.endpoint, allocation.endpoint);
    let (mut player, mut events) = connect(&cluster, &allocation);
    eventually("the fixture admitted the player", || {
        pod_log(&cluster, &name).contains("admitted a player")
    });
    logs.push_str(&pod_logs(&cluster, &name));
    player.disconnect(events.connected[0], euc_transport::DisconnectReason::Closed);
    for _ in 0..20 {
        let now = NetInstant::now();
        player.flush(now).unwrap();
        player.poll(now, &mut events).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    eventually("the server shut down when its session ended", || {
        cluster.allocated_for(session).is_none()
    });
    eventually("the fleet refilled region one", || {
        cluster.ready_in(a) >= ready
    });

    // Region two: the party ends the session and the services release the server.
    let (b, _) = &regions[1];
    let (mut lead, session) = Player::session_in(&services, "cluster-b", b);
    let allocation = lead.join(session);
    keys.push(master.session_key(session).annotation_hex());
    let name = check_allocation(&cluster, &master, session, b, &allocation);
    let (_player, _events) = connect(&cluster, &allocation);
    eventually("the fixture admitted the player", || {
        pod_log(&cluster, &name).contains("admitted a player")
    });
    logs.push_str(&pod_logs(&cluster, &name));
    let call = lead.client.end_session().unwrap();
    lead.wait(call).unwrap();
    eventually("the services released the server", || {
        cluster.allocated_for(session).is_none()
    });

    // No session key in any log (R1.3): the services', the fixtures', the Agones sidecars', and
    // Agones's controllers' and extensions servers'.
    let services_log = services.log.text();
    let agones = agones_logs(&cluster);
    assert!(!agones.is_empty(), "no Agones log was read");
    for key in &keys {
        for (what, text) in [
            ("services", &services_log),
            ("fixture or sidecar", &logs),
            ("Agones", &agones),
        ] {
            assert!(
                !text.contains(key.as_str()) && !text.contains(&key.to_uppercase()),
                "the {what} log holds a session key"
            );
        }
    }
    assert!(
        !logs.contains("service-account token"),
        "a fixture refused Ready"
    );
    println!(
        "cluster: two regions allocated from image sha256:{}, both players admitted, both servers \
         released; no session key in the services', fixtures', Agones sidecars', controllers' or \
         extensions servers' logs ({} bytes of logs searched)",
        cluster.get("image"),
        services_log.len() + logs.len() + agones.len()
    );
}

#[test]
#[ignore = "needs the local cluster: cluster/up.sh"]
fn each_regions_beacon_answers_and_caps_one_source() {
    let cluster = Cluster::load();
    for (region, beacon) in cluster.regions() {
        let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        // up.sh runs each beacon with a burst of 20 and 10 a second after it.
        let pings = 200u64;
        for nonce in 0..pings {
            socket
                .send_to(&encode_beacon(BeaconKind::Ping, nonce), beacon)
                .unwrap();
        }
        let mut buf = [0u8; 64];
        let mut pongs = 0;
        while let Ok((n, from)) = socket.recv_from(&mut buf) {
            assert_eq!(from, beacon);
            assert!(matches!(
                decode_beacon(&buf[..n]),
                Some((BeaconKind::Pong, nonce)) if nonce < pings
            ));
            pongs += 1;
        }
        assert!(pongs >= 1, "{region}: the beacon never answered");
        assert!(pongs <= 25, "{region}: {pongs} pongs to one source");
        println!("cluster: {region}'s beacon answered {pongs} of {pings} pings from one source");
    }
}
