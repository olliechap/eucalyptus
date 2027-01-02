//! ACHT-10: integrity on the wire, end to end on loopback. A server with the transport,
//! replication and anti-cheat plugins and clients with the transport, replication and integrity
//! plugins, stepped frame by frame on simulated clocks.
//!
//! The spec's integrity row: a tampered manifest and a missing heartbeat disconnect in
//! competitive, and PIE is not disconnected. Each disconnect case checks the whole path: the
//! `Notice` reaches the client first, then transport reports `Kicked`, and the server's case
//! book holds the detailed code the wire does not carry.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_anticheat::integrity::{
    anticheat_channels, AcceptedManifests, Attestation, BuildDigest, BuildManifest,
    IntegrityMessage, IntegrityNotice, IntegrityOutcome, IntegrityStamp, DEV_REFUSED, EXECUTABLE,
    HEARTBEAT_STOPPED, KIND_POLICY, MODULES, NOT_ATTESTED, UNKNOWN_MANIFEST,
};
use euc_anticheat::{
    AntiCheatHandle, AntiCheatPluginError, AntiCheatServerConfig, AntiCheatServerPlugin,
    AntiCheatSettings, MatchId, Severity, SubjectId, ViolationEvent, ViolationKind,
};
use euc_anticheat_integrity::{
    manifest_from_files, DevNull, IntegrityClient, IntegrityClientPlugin, ProviderSource,
};
use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
use euc_replication::{
    replication_channels, NetRole, ReplicationHost, ReplicationPlugin, ReplicationRegistry,
};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, ConnectionId, DisconnectReason, Endpoint, EndpointDesc,
    Key, LoopbackNet, NetClock, NetInstant, TokenMinter, TokenParams, TransportEvents,
    TransportPlugin, USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_4143_4854;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 42_000;
const HZ: u32 = 60;
const DT: f64 = 1.0 / 60.0;
/// The shortest interval the setting allows, so the window is 10 s: 600 frames.
const HEARTBEAT_S: u32 = 5;
const WINDOW_FRAMES: u32 = 2 * HEARTBEAT_S * HZ;
const MATCH: MatchId = MatchId(77);

/// A fresh package root with an executable and two modules.
fn package(test: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("euc-acht10-{test}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::write(root.join("game.exe"), b"the game executable").unwrap();
    fs::write(root.join("bin/audio.dll"), b"audio module").unwrap();
    fs::write(root.join("render.dll"), b"render module").unwrap();
    root
}

fn manifest(root: &Path, build: &str) -> BuildManifest {
    manifest_from_files(root, "game.exe", &["render.dll", "bin/audio.dll"], build).unwrap()
}

fn signed(root: &Path, manifest: &BuildManifest) -> ProviderSource {
    ProviderSource::SignedBuild {
        exe: Some(root.join("game.exe")),
        root: root.to_path_buf(),
        manifest: manifest.clone(),
    }
}

fn layout() -> ChannelLayout {
    anticheat_channels(replication_channels(ChannelLayout::builder()))
        .build()
        .unwrap()
}

fn server_key() -> Key {
    Key::derive("euc acht10 tests", b"server")
}

fn addr(port: u16) -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 0, 0, 1], port))
}

fn token_for(client: u64) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: START.as_secs(),
            expires: START.as_secs() + 30,
            // Longer than any stall here, so only integrity disconnects.
            timeout_s: 120,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

fn app() -> App {
    App::new(AppDesc {
        mode: AppMode::Test,
        tick_rate: HZ,
        ..AppDesc::default()
    })
    .unwrap()
}

fn world_and_registry() -> (Arc<Mutex<World>>, Arc<ReplicationRegistry>) {
    let mut world = World::new(WorldDesc::default());
    let reg = Arc::new(ReplicationRegistry::builder().finish(&mut world).unwrap());
    (Arc::new(Mutex::new(world)), reg)
}

struct Client {
    app: App,
    endpoint: Arc<Mutex<Endpoint>>,
    /// `None` for a client without the integrity plugin.
    integrity: Option<IntegrityClient>,
    /// Every disconnect transport reported, in order.
    dropped: Arc<Mutex<Vec<DisconnectReason>>>,
    /// The notice the plugin held when the disconnect was reported.
    notice_at_drop: Arc<Mutex<Option<Option<IntegrityNotice>>>>,
    /// Stepped with the server unless frozen.
    frozen: bool,
}

struct Scene {
    net: LoopbackNet,
    server: App,
    server_endpoint: Arc<Mutex<Endpoint>>,
    /// `None` when the server runs without the anti-cheat plugin.
    ac: Option<AntiCheatHandle>,
    clients: Vec<Client>,
    events: Vec<ViolationEvent>,
}

/// How the server is set up.
struct ServerSetup {
    required: bool,
    accepted: Vec<BuildManifest>,
    accept_dev: bool,
    heartbeat_s: u32,
    plugin: bool,
}

impl ServerSetup {
    fn competitive(accepted: &[&BuildManifest]) -> Self {
        Self {
            required: true,
            accepted: accepted.iter().map(|m| (*m).clone()).collect(),
            accept_dev: false,
            heartbeat_s: HEARTBEAT_S,
            plugin: true,
        }
    }

    fn config(&self) -> AntiCheatServerConfig {
        let settings = AntiCheatSettings {
            integrity_required: self.required,
            heartbeat_s: self.heartbeat_s,
            ..AntiCheatSettings::default()
        };
        let accepted = AcceptedManifests::from_manifests(self.accepted.iter()).unwrap();
        let mut config = AntiCheatServerConfig::from_settings(MATCH, HZ, settings, accepted);
        config.accept_dev = self.accept_dev;
        config
    }
}

impl Scene {
    fn new(setup: &ServerSetup) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        let endpoint = Arc::new(Mutex::new(
            Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap(),
        ));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let (world, reg) = world_and_registry();
        let mut server = app();
        let transport = TransportPlugin::new(
            Arc::clone(&endpoint),
            Arc::clone(&events),
            NetClock::Simulated { start: START },
        );
        server.add_plugin(&transport).unwrap();
        let host = ReplicationHost::new(world, Arc::clone(&endpoint), events, reg).unwrap();
        let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
        server.add_plugin(&replication).unwrap();
        let ac = setup.plugin.then(|| {
            let plugin =
                AntiCheatServerPlugin::new(&replication, transport.poll_time(), setup.config())
                    .unwrap();
            plugin.install(&mut server).unwrap();
            plugin.handle()
        });
        Self {
            net,
            server,
            server_endpoint: endpoint,
            ac,
            clients: Vec::new(),
            events: Vec::new(),
        }
    }

    /// Adds client `id` (1, 2, …) with the integrity plugin on `source`, or without the plugin,
    /// or (`replication: false`) with transport alone.
    fn add_client(&mut self, id: u64, source: Option<ProviderSource>, replication: bool) -> usize {
        let desc = EndpointDesc::client(PROTOCOL, layout());
        let mut endpoint = Endpoint::loopback(desc, &self.net, addr(43_000 + id as u16)).unwrap();
        endpoint.connect(START, token_for(id)).unwrap();
        let endpoint = Arc::new(Mutex::new(endpoint));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let (world, reg) = world_and_registry();
        let mut app = app();
        let transport = TransportPlugin::new(
            Arc::clone(&endpoint),
            Arc::clone(&events),
            NetClock::Simulated { start: START },
        );
        app.add_plugin(&transport).unwrap();
        let mut integrity = None;
        if replication {
            let host = ReplicationHost::new(world, Arc::clone(&endpoint), Arc::clone(&events), reg)
                .unwrap();
            let replication = ReplicationPlugin::new(NetRole::Client, host).unwrap();
            app.add_plugin(&replication).unwrap();
            if let Some(source) = source {
                let plugin =
                    IntegrityClientPlugin::new(&replication, transport.poll_time(), source)
                        .unwrap();
                plugin.install(&mut app).unwrap();
                integrity = Some(plugin.handle());
            }
        }
        let dropped: Arc<Mutex<Vec<DisconnectReason>>> = Arc::default();
        let notice_at_drop: Arc<Mutex<Option<Option<IntegrityNotice>>>> = Arc::default();
        let (seen, at_drop, handle) = (
            Arc::clone(&dropped),
            Arc::clone(&notice_at_drop),
            integrity.clone(),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            40,
            "test.dropped",
            move |_| {
                for (_, reason) in &events.lock().unwrap().disconnected {
                    seen.lock().unwrap().push(*reason);
                    *at_drop.lock().unwrap() = Some(handle.as_ref().and_then(|h| h.notice()));
                }
            },
        );
        self.clients.push(Client {
            app,
            endpoint,
            integrity,
            dropped,
            notice_at_drop,
            frozen: false,
        });
        self.clients.len() - 1
    }

    fn frames(&mut self, n: u32) {
        for _ in 0..n {
            self.server.step_frames(1, DT);
            for c in &mut self.clients {
                if !c.frozen {
                    c.app.step_frames(1, DT);
                }
            }
            if let Some(ac) = &self.ac {
                self.events.extend(ac.take_events());
            }
        }
    }

    fn conn(&self, id: u64) -> Option<ConnectionId> {
        self.server_endpoint
            .lock()
            .unwrap()
            .connections()
            .find(|c| c.client_id() == ClientId(id) && c.is_connected())
            .map(|c| c.id())
    }

    /// Frames until `done`, at most `limit`; the frames run.
    fn until(&mut self, limit: u32, mut done: impl FnMut(&Scene) -> bool) -> u32 {
        for n in 0..limit {
            if done(self) {
                return n;
            }
            self.frames(1);
        }
        assert!(done(self), "not reached in {limit} frames");
        limit
    }

    fn ac(&self) -> &AntiCheatHandle {
        self.ac.as_ref().unwrap()
    }

    fn integrity(&self, i: usize) -> &IntegrityClient {
        self.clients[i].integrity.as_ref().unwrap()
    }

    fn dropped(&self, i: usize) -> Vec<DisconnectReason> {
        self.clients[i].dropped.lock().unwrap().clone()
    }

    /// Integrity events on `conn`, as (code, severity).
    fn integrity_events(&self, conn: ConnectionId) -> Vec<(u16, Severity)> {
        self.events
            .iter()
            .filter(|e| {
                e.kind == ViolationKind::Integrity && e.subject == SubjectId::Connection(conn.0)
            })
            .map(|e| (e.detail.code, e.severity))
            .collect()
    }

    /// Sends raw bytes on the `anticheat` channel from client `i`.
    fn client_send(&self, i: usize, bytes: &[u8]) {
        let mut endpoint = self.clients[i].endpoint.lock().unwrap();
        let channel = endpoint.layout().id("anticheat").unwrap();
        let conn = endpoint
            .connections()
            .find(|c| c.is_connected())
            .map(|c| c.id())
            .unwrap();
        endpoint
            .connection_mut(conn)
            .unwrap()
            .send(channel, bytes)
            .unwrap();
    }

    /// Sends raw bytes on the `anticheat` channel from the server to client `id`.
    fn server_send(&self, id: u64, bytes: &[u8]) {
        let conn = self.conn(id).unwrap();
        let mut endpoint = self.server_endpoint.lock().unwrap();
        let channel = endpoint.layout().id("anticheat").unwrap();
        endpoint
            .connection_mut(conn)
            .unwrap()
            .send(channel, bytes)
            .unwrap();
    }

    /// The case book's events on `conn`, as codes.
    fn case_codes(&self, conn: ConnectionId) -> Vec<u16> {
        self.ac()
            .server(|ac| {
                ac.cases()
                    .cases()
                    .filter(|c| c.subject == SubjectId::Connection(conn.0))
                    .flat_map(|c| c.events.iter().map(|e| e.detail.code).collect::<Vec<_>>())
                    .collect()
            })
            .unwrap()
    }
}

/// Runs a client that the server must disconnect, and checks the whole path: the monitor's
/// verdict, the `Notice` held by the client before transport reports `Kicked`, one kick, and the
/// event's code and severity. Returns the scene and the connection for more checks.
fn kicked(
    setup: &ServerSetup,
    source: ProviderSource,
    limit: u32,
    notice: IntegrityNotice,
    code: u16,
    severity: Severity,
) -> (Scene, ConnectionId) {
    let mut scene = Scene::new(setup);
    let c = scene.add_client(1, Some(source), true);
    scene.until(120, |s| s.conn(1).is_some());
    let conn = scene.conn(1).unwrap();
    scene.until(limit, |s| !s.dropped(c).is_empty());
    assert_eq!(scene.dropped(c), [DisconnectReason::Kicked]);
    // The client held the reason when the disconnect arrived, and still holds it.
    assert_eq!(
        *scene.clients[c].notice_at_drop.lock().unwrap(),
        Some(Some(notice))
    );
    assert_eq!(scene.integrity(c).notice(), Some(notice));
    scene.frames(5);
    let counts = scene.ac().wire_counts();
    assert_eq!((counts.notices_sent, counts.kicks), (1, 1), "{counts:?}");
    assert_eq!(counts.kicks_unacked, 0, "the notice was acked first");
    assert_eq!(scene.integrity_events(conn), [(code, severity)]);
    assert!(scene.conn(1).is_none());
    assert_eq!(scene.ac().integrity_counts().connections, 0);
    (scene, conn)
}

#[test]
fn an_honest_signed_build_stays_connected_and_is_stamped_signed() {
    let root = package("honest");
    let m = manifest(&root, "build-1");
    let mut scene = Scene::new(&ServerSetup::competitive(&[&m]));
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    let conn = scene.conn(1).unwrap();
    scene.frames(5);
    assert_eq!(scene.ac().outcome(conn), Some(IntegrityOutcome::Ok));
    assert_eq!(scene.ac().stamp(conn), Some(IntegrityStamp::Signed));
    // Five windows: only the heartbeats keep it there.
    scene.frames(5 * WINDOW_FRAMES);
    assert!(scene.dropped(c).is_empty());
    assert_eq!(scene.conn(1), Some(conn));
    assert!(scene.events.is_empty(), "{:?}", scene.events);
    let sent = scene.integrity(c).counts();
    assert_eq!(sent.attestations_sent, 1);
    // One every 5 s over a little more than 50 s.
    assert!((9..=11).contains(&sent.heartbeats_sent), "{sent:?}");
    assert_eq!(scene.integrity(c).heartbeat_s(), Some(HEARTBEAT_S as u16));
    let counts = scene.ac().wire_counts();
    assert_eq!(
        (counts.policies_sent, counts.notices_sent, counts.kicks),
        (1, 0, 0)
    );
    assert_eq!(scene.ac().integrity_counts().ignored_heartbeats, 0);
    assert_eq!(scene.ac().internal_errors(), 0);
}

#[test]
fn a_tampered_executable_is_told_why_then_disconnected() {
    let root = package("exe");
    let m = manifest(&root, "build-1");
    fs::write(root.join("game.exe"), b"the game executable, patched").unwrap();
    let (scene, conn) = kicked(
        &ServerSetup::competitive(&[&m]),
        signed(&root, &m),
        300,
        IntegrityNotice::BuildMismatch,
        EXECUTABLE,
        Severity::Review,
    );
    // The detailed code is in the case; the wire said only `BuildMismatch`.
    assert_eq!(scene.case_codes(conn), [EXECUTABLE]);
    let filed = scene
        .ac()
        .server(|ac| ac.cases().cases().map(|c| c.match_id).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(filed, [MATCH], "filed under the host's match");
}

#[test]
fn a_tampered_module_and_an_unknown_manifest_get_the_same_coarse_notice() {
    let root = package("module");
    let m = manifest(&root, "build-1");
    fs::write(root.join("render.dll"), b"render module, replaced").unwrap();
    let (scene, conn) = kicked(
        &ServerSetup::competitive(&[&m]),
        signed(&root, &m),
        300,
        IntegrityNotice::BuildMismatch,
        MODULES,
        Severity::Review,
    );
    assert_eq!(scene.case_codes(conn), [MODULES]);

    // A stale build: its manifest is not one the server accepts. `Info`, so no case, and the
    // same notice on the wire.
    let root = package("stale");
    let old = manifest(&root, "build-0");
    let new = manifest(&root, "build-1");
    let (scene, conn) = kicked(
        &ServerSetup::competitive(&[&new]),
        signed(&root, &old),
        300,
        IntegrityNotice::BuildMismatch,
        UNKNOWN_MANIFEST,
        Severity::Info,
    );
    assert!(scene.case_codes(conn).is_empty());
}

#[test]
fn a_missing_heartbeat_is_disconnected_after_twice_the_interval() {
    let root = package("beat");
    let m = manifest(&root, "build-1");
    let mut scene = Scene::new(&ServerSetup::competitive(&[&m]));
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    let conn = scene.conn(1).unwrap();
    scene.frames(5);
    assert_eq!(scene.ac().stamp(conn), Some(IntegrityStamp::Signed));
    // The client's provider stops, as a suspended or patched-out one does.
    scene.integrity(c).set_paused(true);
    let frames = scene.until(WINDOW_FRAMES + 60, |s| !s.dropped(c).is_empty());
    // Twice the interval after the attestation, give or take the frames either way and the
    // notice's round trip.
    assert!(
        (WINDOW_FRAMES - 10..=WINDOW_FRAMES + 10).contains(&frames),
        "dropped after {frames} frames"
    );
    assert_eq!(scene.dropped(c), [DisconnectReason::Kicked]);
    assert_eq!(
        scene.integrity(c).notice(),
        Some(IntegrityNotice::HeartbeatStopped)
    );
    assert_eq!(
        scene.integrity_events(conn),
        [(HEARTBEAT_STOPPED, Severity::Info)]
    );
    assert_eq!(scene.ac().wire_counts().kicks, 1);
}

#[test]
fn a_client_that_never_attests_is_disconnected() {
    // The hash fails (no executable), so the client attests nothing.
    let root = package("never");
    let m = manifest(&root, "build-1");
    fs::remove_file(root.join("game.exe")).unwrap();
    let (scene, _) = kicked(
        &ServerSetup::competitive(&[&m]),
        signed(&root, &m),
        WINDOW_FRAMES + 120,
        IntegrityNotice::NotAttested,
        NOT_ATTESTED,
        Severity::Info,
    );
    assert!(scene.integrity(0).provider_failed());

    // A client without the plugin at all is the same to the server.
    let mut scene = Scene::new(&ServerSetup::competitive(&[&m]));
    let c = scene.add_client(1, None, true);
    scene.until(WINDOW_FRAMES + 120, |s| !s.dropped(c).is_empty());
    assert_eq!(scene.dropped(c), [DisconnectReason::Kicked]);
}

#[test]
fn nothing_is_disconnected_when_integrity_is_not_required() {
    let root = package("optional");
    let m = manifest(&root, "build-1");
    fs::write(root.join("game.exe"), b"patched").unwrap();
    let mut setup = ServerSetup::competitive(&[&m]);
    setup.required = false;
    let mut scene = Scene::new(&setup);
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    let conn = scene.conn(1).unwrap();
    scene.integrity(c).set_paused(true);
    scene.frames(2 * WINDOW_FRAMES);
    // Both findings are filed, and nobody is told or kicked.
    assert_eq!(
        scene.integrity_events(conn),
        [
            (EXECUTABLE, Severity::Review),
            (HEARTBEAT_STOPPED, Severity::Info)
        ]
    );
    assert!(scene.dropped(c).is_empty());
    assert_eq!(scene.integrity(c).notice(), None);
    assert_eq!(scene.ac().stamp(conn), None, "a mismatch is never stamped");
    let counts = scene.ac().wire_counts();
    assert_eq!((counts.notices_sent, counts.kicks), (0, 0));
}

#[test]
fn pie_accepts_a_dev_build_and_never_kicks_it_for_a_paused_heartbeat() {
    // An editor, PIE or dev server: integrity required, dev accepted, no manifests at all.
    let mut setup = ServerSetup::competitive(&[]);
    setup.accept_dev = true;
    let mut scene = Scene::new(&setup);
    let c = scene.add_client(
        1,
        Some(ProviderSource::Ready(Box::new(DevNull::new()))),
        true,
    );
    scene.until(240, |s| s.integrity(c).attested());
    let conn = scene.conn(1).unwrap();
    scene.frames(5);
    assert_eq!(
        scene.ac().outcome(conn),
        Some(IntegrityOutcome::DevAccepted)
    );
    assert_eq!(scene.ac().stamp(conn), Some(IntegrityStamp::Dev));
    // Held in a debugger for three windows.
    scene.integrity(c).set_paused(true);
    scene.frames(3 * WINDOW_FRAMES);
    assert!(scene.dropped(c).is_empty());
    assert_eq!(scene.conn(1), Some(conn));
    assert_eq!(scene.integrity(c).notice(), None);
    // The stop is still on record, as `Info`.
    assert_eq!(
        scene.integrity_events(conn),
        [(HEARTBEAT_STOPPED, Severity::Info)]
    );
    assert_eq!(scene.ac().wire_counts().kicks, 0);
    assert_eq!(scene.ac().stamp(conn), Some(IntegrityStamp::Dev));
}

#[test]
fn pie_still_disconnects_a_client_that_never_attests() {
    // The dev exemption reaches only a connection stamped `Dev`: one that never attests has no
    // stamp, and skipping the attestation must not be a way round the check.
    let mut setup = ServerSetup::competitive(&[]);
    setup.accept_dev = true;
    let mut scene = Scene::new(&setup);
    let c = scene.add_client(1, None, true);
    scene.until(WINDOW_FRAMES + 120, |s| !s.dropped(c).is_empty());
    assert_eq!(scene.dropped(c), [DisconnectReason::Kicked]);
    assert_eq!(scene.ac().wire_counts().kicks, 1);
}

#[test]
fn a_shipping_server_refuses_a_dev_build() {
    let root = package("dev");
    let m = manifest(&root, "build-1");
    kicked(
        &ServerSetup::competitive(&[&m]),
        ProviderSource::Ready(Box::new(DevNull::new())),
        300,
        IntegrityNotice::DevRefused,
        DEV_REFUSED,
        Severity::Info,
    );
}

#[test]
fn the_client_heartbeats_at_the_servers_interval() {
    let root = package("interval");
    let m = manifest(&root, "build-1");
    let mut setup = ServerSetup::competitive(&[&m]);
    setup.heartbeat_s = 7;
    let mut scene = Scene::new(&setup);
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    assert_eq!(scene.integrity(c).heartbeat_s(), Some(7));
    // 70 s: ten heartbeats at 7 s, where the local default of 30 s would give two.
    scene.frames(70 * HZ + 30);
    assert_eq!(scene.integrity(c).counts().heartbeats_sent, 10);
    assert!(scene.dropped(c).is_empty());
}

#[test]
fn a_server_stall_flags_nobody() {
    let root = package("stall");
    let m = manifest(&root, "build-1");
    let mut scene = Scene::new(&ServerSetup::competitive(&[&m]));
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    let conn = scene.conn(1).unwrap();
    scene.frames(30);
    // The server's process stalls for three intervals while the client keeps running: its
    // heartbeats queue up, and the next server frame is 15 s later on the server's clock.
    for _ in 0..3 * HEARTBEAT_S * HZ {
        scene.clients[c].app.step_frames(1, DT);
    }
    scene.server.step_frames(1, f64::from(3 * HEARTBEAT_S));
    scene.frames(120);
    assert!(scene.dropped(c).is_empty());
    assert_eq!(scene.conn(1), Some(conn));
    assert!(scene.events.is_empty(), "{:?}", scene.events);
    assert_eq!(scene.ac().wire_counts().notices_sent, 0);
}

#[test]
fn a_client_that_never_acks_the_notice_is_kicked_within_the_grace() {
    let root = package("noack");
    let m = manifest(&root, "build-1");
    let mut scene = Scene::new(&ServerSetup::competitive(&[&m]));
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    scene.frames(5);
    // The client's process hangs: no heartbeat, and no ack for anything the server sends.
    scene.clients[c].frozen = true;
    scene.until(WINDOW_FRAMES + 60, |s| {
        s.ac().wire_counts().notices_sent == 1
    });
    let frames = scene.until(3 * HZ, |s| s.conn(1).is_none());
    // The grace is four round trips, at least 250 ms and at most 2 s.
    assert!(
        (15..=2 * HZ + 2).contains(&frames),
        "kicked after {frames} frames"
    );
    let counts = scene.ac().wire_counts();
    assert_eq!((counts.kicks, counts.kicks_unacked), (1, 1));
}

#[test]
fn an_attestation_before_hello_or_a_second_one_changes_nothing() {
    let root = package("order");
    let m = manifest(&root, "build-1");
    let mut scene = Scene::new(&ServerSetup::competitive(&[&m]));
    // Client 2 runs transport alone: it never sends replication's `Hello`.
    let raw = scene.add_client(2, None, false);
    scene.until(120, |s| s.conn(2).is_some());
    let honest = Attestation {
        stamp: IntegrityStamp::Signed,
        manifest: m.manifest_digest(),
        executable: m.executable.1,
        modules: m.module_digest(),
    };
    scene.client_send(raw, &IntegrityMessage::Attest(honest).encode());
    scene.frames(30);
    let conn2 = scene.conn(2).unwrap();
    assert_eq!(scene.ac().wire_counts().before_hello, 1);
    assert_eq!(scene.ac().outcome(conn2), None);
    assert_eq!(scene.ac().stamp(conn2), None);
    assert_eq!(scene.ac().integrity_counts().connections, 0);

    // Client 1 attests `Signed`, then sends a `Dev` attestation and a tampered one.
    let c = scene.add_client(1, Some(signed(&root, &m)), true);
    scene.until(240, |s| s.integrity(c).attested());
    let conn = scene.conn(1).unwrap();
    scene.frames(5);
    let dev = Attestation {
        stamp: IntegrityStamp::Dev,
        manifest: BuildDigest::MISSING,
        executable: BuildDigest::MISSING,
        modules: BuildDigest::MISSING,
    };
    scene.client_send(c, &IntegrityMessage::Attest(dev).encode());
    let bad = Attestation {
        executable: BuildDigest::of(b"other"),
        ..honest
    };
    scene.client_send(c, &IntegrityMessage::Attest(bad).encode());
    // And things only a server sends, and bytes that do not decode.
    scene.client_send(c, &IntegrityMessage::Policy { heartbeat_s: 1 }.encode());
    scene.client_send(
        c,
        &IntegrityMessage::Notice(IntegrityNotice::DevRefused).encode(),
    );
    scene.client_send(c, &[9, 9, 9]);
    scene.client_send(c, &[]);
    scene.frames(30);
    assert_eq!(scene.ac().integrity_counts().repeat_attestations, 2);
    assert_eq!(scene.ac().outcome(conn), Some(IntegrityOutcome::Ok));
    assert_eq!(scene.ac().stamp(conn), Some(IntegrityStamp::Signed));
    let counts = scene.ac().wire_counts();
    assert_eq!((counts.wrong_direction, counts.malformed), (2, 2));
    assert!(scene.events.is_empty(), "{:?}", scene.events);
    assert!(scene.dropped(c).is_empty());
}

#[test]
fn the_client_clamps_the_servers_interval_and_ignores_unknown_versions() {
    // A server without the anti-cheat plugin, so the test sends what a hostile or broken one
    // would.
    let mut setup = ServerSetup::competitive(&[]);
    setup.plugin = false;
    let mut scene = Scene::new(&setup);
    let c = scene.add_client(
        1,
        Some(ProviderSource::Ready(Box::new(DevNull::new()))),
        true,
    );
    scene.until(120, |s| s.conn(1).is_some());
    scene.frames(10);
    assert_eq!(scene.integrity(c).heartbeat_s(), None);
    assert!(!scene.integrity(c).attested(), "nothing before a Policy");

    // An unknown wire version, a truncated one and an unknown notice reason are ignored.
    scene.server_send(1, &[KIND_POLICY, 2, 1, 0]);
    scene.server_send(1, &[KIND_POLICY, 1, 1]);
    scene.server_send(1, &[4, 1, 99, 0]);
    scene.server_send(1, &[4, 7, 1, 0]);
    scene.frames(10);
    assert_eq!(scene.integrity(c).counts().ignored, 4);
    assert_eq!(scene.integrity(c).heartbeat_s(), None);
    assert_eq!(scene.integrity(c).notice(), None);

    // One second: clamped to 5, so a second a beat cannot be asked for.
    scene.server_send(1, &IntegrityMessage::Policy { heartbeat_s: 1 }.encode());
    scene.frames(10);
    assert_eq!(scene.integrity(c).heartbeat_s(), Some(5));
    assert!(scene.integrity(c).attested());
    let before = scene.integrity(c).counts().heartbeats_sent;
    scene.frames(20 * HZ);
    assert_eq!(scene.integrity(c).counts().heartbeats_sent - before, 4);

    // 65535 s: clamped to 120.
    scene.server_send(
        1,
        &IntegrityMessage::Policy {
            heartbeat_s: u16::MAX,
        }
        .encode(),
    );
    scene.frames(10);
    assert_eq!(scene.integrity(c).heartbeat_s(), Some(120));
}

#[test]
fn the_plugins_refuse_what_they_cannot_run_on() {
    let root = package("refuse");
    let m = manifest(&root, "build-1");
    let server_parts = |layout: ChannelLayout| {
        let net = LoopbackNet::new();
        let desc = EndpointDesc::server(PROTOCOL, layout, server_key());
        let endpoint = Arc::new(Mutex::new(
            Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap(),
        ));
        let events = Arc::new(Mutex::new(TransportEvents::default()));
        let (world, reg) = world_and_registry();
        let transport = TransportPlugin::new(
            Arc::clone(&endpoint),
            Arc::clone(&events),
            NetClock::Simulated { start: START },
        );
        let host = ReplicationHost::new(world, endpoint, events, reg).unwrap();
        (transport, host)
    };
    let accepted = || AcceptedManifests::from_manifests([&m]).unwrap();
    let required = |accepted: AcceptedManifests| {
        let settings = AntiCheatSettings {
            integrity_required: true,
            ..AntiCheatSettings::default()
        };
        AntiCheatServerConfig::from_settings(MATCH, HZ, settings, accepted)
    };

    // No manifests, integrity required, dev refused: every client would be kicked, so the
    // server does not start.
    let (transport, host) = server_parts(layout());
    let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
    let refused = AntiCheatServerPlugin::new(
        &replication,
        transport.poll_time(),
        required(AcceptedManifests::new()),
    );
    assert!(matches!(refused, Err(AntiCheatPluginError::NoManifests)));
    // The same config starts when dev builds are accepted, or when integrity is optional.
    let mut dev = required(AcceptedManifests::new());
    dev.accept_dev = true;
    assert!(AntiCheatServerPlugin::new(&replication, transport.poll_time(), dev).is_ok());
    let optional = AntiCheatServerConfig::new(MATCH, HZ, AcceptedManifests::new());
    let plugin = AntiCheatServerPlugin::new(&replication, transport.poll_time(), optional).unwrap();
    // NETC-64: at another rate than the kernel's it would measure honest players at the wrong speed.
    let mut app = App::new(AppDesc {
        tick_rate: HZ / 2,
        ..AppDesc::default()
    })
    .unwrap();
    assert!(matches!(
        plugin.install(&mut app),
        Err(AntiCheatPluginError::TickRate { kernel, config: HZ }) if kernel == HZ / 2
    ));
    // A client plugin on a server's replication.
    let on_server = IntegrityClientPlugin::new(
        &replication,
        transport.poll_time(),
        ProviderSource::Ready(Box::new(DevNull::new())),
    );
    assert!(on_server.is_err());

    // A layout without the channel.
    let bare = replication_channels(ChannelLayout::builder())
        .build()
        .unwrap();
    let (transport, host) = server_parts(bare);
    let replication = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
    let refused =
        AntiCheatServerPlugin::new(&replication, transport.poll_time(), required(accepted()));
    assert!(matches!(refused, Err(AntiCheatPluginError::Layout(_))));

    // A server plugin on a client's replication.
    let net = LoopbackNet::new();
    let endpoint = Arc::new(Mutex::new(
        Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(43_900)).unwrap(),
    ));
    let events = Arc::new(Mutex::new(TransportEvents::default()));
    let (world, reg) = world_and_registry();
    let transport = TransportPlugin::new(
        Arc::clone(&endpoint),
        Arc::clone(&events),
        NetClock::Simulated { start: START },
    );
    let host = ReplicationHost::new(world, endpoint, events, reg).unwrap();
    let replication = ReplicationPlugin::new(NetRole::Client, host).unwrap();
    let refused =
        AntiCheatServerPlugin::new(&replication, transport.poll_time(), required(accepted()));
    assert!(matches!(refused, Err(AntiCheatPluginError::NotServer)));
}

/// The Definition of done line, "A competitive client with a mismatched manifest is
/// disconnected. PIE is not.", with `anticheat.integrity_required` turned on by the settings
/// rule from `gameplay.competitive` rather than set directly.
#[test]
fn a_competitive_mode_turns_integrity_on_through_the_settings_rule() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../docs/game-engine/modules");
    let read =
        |rel: &str| ModuleSettings::from_ron(&fs::read_to_string(docs.join(rel)).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![
        read("networking/anti-cheat.settings.ron"),
        read("gameplay/gameplay-framework.settings.ron"),
    ]);
    let mut saved = Values::new();
    saved.set("gameplay.competitive", SettingValue::Bool(true));
    // The rule is broken until integrity is on; its fix is what the studio applies.
    let resolved = catalogue.resolve(&saved, None);
    let broken = catalogue.violations(&resolved);
    let fixes: Vec<(String, SettingValue)> = broken
        .iter()
        .filter_map(|v| v.rule.then.fix())
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    assert_eq!(
        fixes,
        [(
            "anticheat.integrity_required".to_owned(),
            SettingValue::Bool(true)
        )]
    );
    for (key, value) in fixes {
        saved.set(key, value);
    }
    assert!(catalogue
        .violations(&catalogue.resolve(&saved, None))
        .is_empty());
    saved.set(
        "anticheat.heartbeat_s",
        SettingValue::Int(i64::from(HEARTBEAT_S)),
    );

    let root = package("competitive");
    let m = manifest(&root, "build-1");
    fs::write(root.join("render.dll"), b"swapped").unwrap();
    let accepted = AcceptedManifests::from_manifests([&m]).unwrap();
    let config = AntiCheatServerConfig::from_values(MATCH, HZ, &saved, accepted);
    assert!(config.settings.integrity_required);
    assert_eq!(config.settings.heartbeat_s, HEARTBEAT_S);
    // The same server as `ServerSetup::competitive`, so the mismatch is disconnected.
    kicked(
        &ServerSetup::competitive(&[&m]),
        signed(&root, &m),
        300,
        IntegrityNotice::BuildMismatch,
        MODULES,
        Severity::Review,
    );
}
