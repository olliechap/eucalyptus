//! Anti-cheat's server plugin on the shared scene (ACHT-10): the soaks run the engine's
//! validators and the integrity monitor through `AntiCheatServerPlugin`, as a host runs them,
//! instead of a test's own `AntiCheatServer`.
//!
//! The server is a dev server in the competitive shape: integrity required, dev builds
//! accepted (`tools`), no manifests. Every client attests with `DevNull` and heartbeats at the
//! server's 5 s, so a soak crosses the 10 s window many times.

// Only the soaks' test binaries use it.
#![allow(dead_code)]

use std::cell::RefCell;

use euc_anticheat::integrity::{anticheat_channels, AcceptedManifests};
use euc_anticheat::{
    AntiCheatHandle, AntiCheatServerConfig, AntiCheatServerPlugin, AntiCheatSettings, EngineChecks,
    InputLimits, MatchId,
};
use euc_anticheat_integrity::{DevNull, IntegrityClient, IntegrityClientPlugin, ProviderSource};
use euc_gameplay_net::harness::{intent, Setup};
use euc_kernel::App;
use euc_replication::ReplicationPlugin;
use euc_transport::TransportPlugin;

/// The host's match in these scenes.
pub const MATCH: MatchId = MatchId(2);
/// The server's heartbeat interval: the setting's minimum.
pub const HEARTBEAT_S: u32 = 5;

/// What the hooks installed while the scene was built.
pub struct Installed {
    pub server: AntiCheatHandle,
    pub checks: EngineChecks,
    pub clients: Vec<IntegrityClient>,
}

thread_local! {
    static SERVER: RefCell<Option<(AntiCheatHandle, EngineChecks)>> = const { RefCell::new(None) };
    static CLIENTS: RefCell<Vec<IntegrityClient>> = const { RefCell::new(Vec::new()) };
}

fn server(app: &mut App, replication: &ReplicationPlugin, transport: &TransportPlugin) {
    let settings = AntiCheatSettings {
        integrity_required: true,
        heartbeat_s: HEARTBEAT_S,
        ..AntiCheatSettings::default()
    };
    let hz = app.clock().tick_rate();
    let mut config =
        AntiCheatServerConfig::from_settings(MATCH, hz, settings, AcceptedManifests::new());
    config.accept_dev = true;
    let plugin = AntiCheatServerPlugin::new(replication, transport.poll_time(), config).unwrap();
    let schema = intent().layout.schema().clone();
    let checks = plugin
        .register_engine_validators(&schema, InputLimits::default())
        .unwrap();
    plugin.install(app).unwrap();
    SERVER.with(|s| *s.borrow_mut() = Some((plugin.handle(), checks)));
    CLIENTS.with(|c| c.borrow_mut().clear());
}

fn client(app: &mut App, replication: &ReplicationPlugin, transport: &TransportPlugin) {
    let plugin = IntegrityClientPlugin::new(
        replication,
        transport.poll_time(),
        ProviderSource::Ready(Box::new(DevNull::new())),
    )
    .unwrap();
    plugin.install(app).unwrap();
    CLIENTS.with(|c| c.borrow_mut().push(plugin.handle()));
}

/// `setup` with the `anticheat` channel on both ends, the server plugin with every engine
/// validator, and the integrity plugin on every client.
pub fn with_anticheat(setup: Setup) -> Setup {
    Setup {
        channels: Some(anticheat_channels),
        server_plugins: Some(server),
        client_plugins: Some(client),
        ..setup
    }
}

/// What the last scene built on this thread installed, once: `None` for a scene built without
/// [`with_anticheat`].
pub fn installed() -> Option<Installed> {
    let (server, checks) = SERVER.with(|s| s.borrow_mut().take())?;
    let clients = CLIENTS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    Some(Installed {
        server,
        checks,
        clients,
    })
}
