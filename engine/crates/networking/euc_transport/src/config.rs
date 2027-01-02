//! Transport settings, read from the `net.*` keys in `transport.settings.ron`.

use euc_reflect::settings::SettingValue;
use euc_reflect::CVarRegistry;

use crate::{EndpointRole, PacketLogMode, TransportError};

/// The transport's settings file, the catalogue a session's `net.*` values are checked against.
pub const TRANSPORT_SETTINGS: &str =
    include_str!("../../../../../docs/game-engine/modules/networking/transport.settings.ron");

pub const MTU_FLOOR_KEY: &str = "net.mtu_floor";
pub const MTU_MAX_KEY: &str = "net.mtu_max";
pub const TIMEOUT_KEY: &str = "net.timeout_s";
pub const KEEPALIVE_KEY: &str = "net.keepalive_ms";
pub const TOKEN_EXPIRY_KEY: &str = "net.token_expiry_s";
/// The `Session` setting that turns on [`crate::CryptoConfig::insecure_dev`] in a `tools` build,
/// read from a session's own values by [`crate::EndpointDesc::apply_session`] (TRAN-29).
/// Transport never reads it from resolved settings, so no saved value, remote config or player
/// can accept dev tokens.
#[cfg(feature = "tools")]
pub const ALLOW_INSECURE_KEY: &str = "net.allow_insecure";
pub const UNACKED_CAP_KEY: &str = "net.reliable_unacked_cap_kb";
pub const ARENA_KEY: &str = "net.reliable_arena_kb";
pub const CC_ENABLED_KEY: &str = "net.cc.enabled";
pub const CC_QUEUE_DELAY_KEY: &str = "net.cc.queue_delay_ms";
pub const MAX_CONNECTIONS_KEY: &str = "net.max_connections";
/// `net.recv_datagrams_per_s` (TRAN-17).
pub const RECV_DATAGRAMS_KEY: &str = "net.recv_datagrams_per_s";
/// `net.io_unconfirmed_ip_per_s` (TRAN-18).
pub const UNCONFIRMED_IP_RATE_KEY: &str = "net.io_unconfirmed_ip_per_s";
/// `net.io_unconfirmed_ip_burst` (TRAN-18).
pub const UNCONFIRMED_IP_BURST_KEY: &str = "net.io_unconfirmed_ip_burst";
/// `net.handshakes_per_s` (TRAN-53).
pub const HANDSHAKES_KEY: &str = "net.handshakes_per_s";
/// `net.handshake_burst` (TRAN-53).
pub const HANDSHAKE_BURST_KEY: &str = "net.handshake_burst";
pub const IO_BACKEND_KEY: &str = "net.io_backend";
pub const IO_THREADS_KEY: &str = "net.io_threads";
pub const SOCKET_BUFFER_KEY: &str = "net.socket_buffer_kb";
pub const DSCP_KEY: &str = "net.dscp";
/// The DSCP code point game traffic is marked with: Expedited Forwarding.
pub const DSCP_EF: u8 = 46;
/// The most network IO threads a server runs.
pub const MAX_IO_THREADS: usize = 4;
/// Connections per IO thread when `net.io_threads` is 0.
const CONNECTIONS_PER_IO_THREAD: u32 = 64;
pub const CONDITIONER_KEY: &str = "net.conditioner";
pub const PACKET_LOG_KEY: &str = "net.packet_log";

/// How datagrams reach the OS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IoBackend {
    /// [`IoBackend::Batched`] on a server. Clients always use [`IoBackend::Portable`].
    Auto,
    /// Non-blocking `std` sockets through `euc_platform`, one datagram per call, on the
    /// endpoint's thread.
    Portable,
    /// Servers: network IO threads that receive through `euc_platform`'s batched calls, and
    /// sends batched at each pump ([`crate::ServerUdpIo`]). `sendmmsg`/`recvmmsg` on Linux.
    Batched,
    /// Linux `io_uring` batching (phase 6).
    IoUring,
    /// Windows Registered IO (phase 6).
    Rio,
}

impl IoBackend {
    /// The backend this build uses for `self` on an endpoint of `role`, or an error for one not
    /// built yet. The setting is a server's: a client always gets [`IoBackend::Portable`].
    pub fn resolve(self, role: EndpointRole) -> Result<IoBackend, TransportError> {
        match (self, role) {
            (IoBackend::IoUring | IoBackend::Rio, _) => {
                Err(TransportError::BackendUnavailable(self))
            }
            (_, EndpointRole::Client) => Ok(IoBackend::Portable),
            (IoBackend::Auto | IoBackend::Batched, EndpointRole::Server) => Ok(IoBackend::Batched),
            (IoBackend::Portable, EndpointRole::Server) => Ok(IoBackend::Portable),
        }
    }

    /// The setting's value for this backend.
    pub fn name(self) -> &'static str {
        match self {
            IoBackend::Auto => "auto",
            IoBackend::Portable => "portable",
            IoBackend::Batched => "batched",
            IoBackend::IoUring => "io_uring",
            IoBackend::Rio => "rio",
        }
    }
}

/// How many network IO threads a batched server starts. Without a reuse-port group the kernel
/// load-balances (`balances`, Linux and Android), one. Otherwise a non-zero `setting`
/// (`net.io_threads`) as given, up to [`MAX_IO_THREADS`]; 0 means one per 64 of `max_connections`,
/// from 1 to [`MAX_IO_THREADS`] and below `cores`. Read once at bind: changing a group's size
/// remaps most peers.
pub fn resolve_io_threads(
    setting: u32,
    max_connections: u32,
    cores: usize,
    balances: bool,
) -> usize {
    if !balances {
        return 1;
    }
    if setting > 0 {
        return (setting as usize).min(MAX_IO_THREADS);
    }
    let cap = MAX_IO_THREADS.min(cores.saturating_sub(1).max(1));
    (max_connections.div_ceil(CONNECTIONS_PER_IO_THREAD) as usize).clamp(1, cap)
}

/// The transport's config for a WebTransport session whose datagrams hold at most
/// `max_datagram` bytes: the MTU capped there (never raised), and path MTU discovery off
/// (`mtu_max` at the MTU). `None` when the session's datagrams are too small for a packet the
/// transport can build (below [`MIN_WEB_DATAGRAM`]). Used by the browser's WebTransport socket (TRAN-34).
pub fn web_transport_config(
    mut config: TransportConfig,
    max_datagram: usize,
) -> Option<TransportConfig> {
    if max_datagram < MIN_WEB_DATAGRAM {
        return None;
    }
    let cap = max_datagram
        .min(crate::wire::MAX_DATAGRAM)
        .min(usize::from(u16::MAX)) as u16;
    config.mtu = config.mtu.min(cap);
    config.mtu_max = config.mtu;
    Some(config)
}

/// The smallest `maxDatagramSize` the transport accepts: a packet with its header, a block and
/// an input frame fits well inside it. Chrome reports about 1,200 bytes less QUIC overhead.
pub const MIN_WEB_DATAGRAM: usize = 1000;

/// Every tunable the transport reads. Defaults are the settings file's defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct TransportConfig {
    /// The datagram size (UDP payload) every connection starts at and never goes below, in
    /// bytes: `net.mtu_floor`. Fragments and unreliable messages are sized for it.
    pub mtu: u16,
    /// The largest datagram path MTU discovery probes: `net.mtu_max`. At or below `mtu`, no
    /// probing.
    pub mtu_max: u16,
    /// `net.timeout_s`, used when a token does not set its own timeout.
    pub timeout_s: u16,
    /// `net.keepalive_ms`.
    pub keepalive_ms: u32,
    /// `net.token_expiry_s`: servers refuse tokens that live longer than this.
    pub token_expiry_s: u32,
    /// `net.reliable_unacked_cap_kb` in bytes: past this, reliable sends return `WouldBlock`.
    pub reliable_unacked_cap: usize,
    /// `net.reliable_arena_kb` in bytes: the most reliable data one connection holds.
    pub reliable_arena: usize,
    /// `net.cc.enabled`.
    pub cc_enabled: bool,
    /// `net.cc.queue_delay_ms`.
    pub cc_queue_delay_ms: u32,
    /// `net.max_connections`.
    pub max_connections: u32,
    /// `net.io_backend`.
    pub io_backend: IoBackend,
    /// `net.io_threads`: a batched server's network IO threads, or 0 to size them from
    /// `max_connections` ([`resolve_io_threads`]).
    pub io_threads: u32,
    /// `net.socket_buffer_kb` in bytes: each server UDP socket's send and receive buffer request.
    pub socket_buffer: usize,
    /// `net.dscp`: mark a server's game packets EF ([`DSCP_EF`]) where the OS allows it.
    pub dscp: bool,
    /// `net.conditioner`: a profile name, or `None` for off.
    pub conditioner: Option<String>,
    /// `net.packet_log`: which endpoints keep the 2 s packet log ring.
    pub packet_log: PacketLogMode,
    /// Send budget per connection until replication sets one, in bytes per second.
    pub default_send_budget: u32,
    /// The shortest retransmission timeout, in ms (two 60 Hz ticks).
    pub min_rto_ms: u32,
    /// How often handshake packets repeat until answered, in ms.
    pub handshake_resend_ms: u32,
    /// `net.recv_datagrams_per_s`: the datagrams a second a server opens from one connection;
    /// the rest are dropped before decryption (TRAN-17).
    pub recv_datagrams_per_s: u32,
    /// The most a connection's receive budget holds: a quarter second of
    /// `recv_datagrams_per_s`, so a burst after a stall still opens.
    pub recv_burst: u32,
    /// `net.io_unconfirmed_ip_per_s`: the datagrams a second a server's IO thread queues from
    /// one IP (IPv6 by /64) for sources with no confirmed connection (TRAN-18).
    pub io_unconfirmed_ip_per_s: u32,
    /// `net.io_unconfirmed_ip_burst`: that bucket's depth, clamped by the IO thread to a
    /// quarter of its inbox's unconfirmed share.
    pub io_unconfirmed_ip_burst: u32,
    /// `net.handshakes_per_s`: the joins a second a server takes from one address (IPv6 by /64),
    /// past [`Self::handshake_burst`] (TRAN-53).
    pub handshakes_per_s: u32,
    /// `net.handshake_burst`: the joins it takes from one address at once.
    pub handshake_burst: u32,
    /// How often a server takes what its IO threads received: its tick rate. Each thread's inbox
    /// has room for what arrives between two ticks, so a slower server needs larger ones
    /// (TRAN-54). No `net.*` setting: give it the rate the server's kernel runs at. Netcode
    /// refuses a server whose inboxes were sized for a faster one.
    pub server_tick_hz: u32,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            mtu: 1200,
            mtu_max: 1452,
            timeout_s: 10,
            keepalive_ms: 250,
            token_expiry_s: 30,
            reliable_unacked_cap: 64 * 1024,
            reliable_arena: 256 * 1024,
            cc_enabled: true,
            cc_queue_delay_ms: 25,
            max_connections: 150,
            io_backend: IoBackend::Auto,
            io_threads: 0,
            socket_buffer: 4096 * 1024,
            dscp: true,
            conditioner: None,
            packet_log: PacketLogMode::Server,
            default_send_budget: 128 * 1024,
            min_rto_ms: 33,
            handshake_resend_ms: 100,
            recv_datagrams_per_s: 2000,
            recv_burst: 500,
            io_unconfirmed_ip_per_s: 1000,
            io_unconfirmed_ip_burst: 60,
            handshakes_per_s: 20,
            handshake_burst: 40,
            server_tick_hz: 60,
        }
    }
}

impl TransportConfig {
    /// Reads every `net.*` setting the transport uses. Missing or out-of-range values keep
    /// their defaults.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut c = Self::default();
        let int = |key: &str, min: f64, max: f64| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= min && *v <= max)
        };
        let flag = |key: &str| get(key).and_then(|v| v.as_bool());
        if let Some(v) = int(MTU_FLOOR_KEY, 1000.0, 1452.0) {
            c.mtu = v as u16;
        }
        if let Some(v) = int(MTU_MAX_KEY, 1200.0, 1472.0) {
            c.mtu_max = v as u16;
        }
        if let Some(v) = int(TIMEOUT_KEY, 2.0, 120.0) {
            c.timeout_s = v as u16;
        }
        if let Some(v) = int(KEEPALIVE_KEY, 50.0, 5000.0) {
            c.keepalive_ms = v as u32;
        }
        if let Some(v) = int(TOKEN_EXPIRY_KEY, 5.0, 300.0) {
            c.token_expiry_s = v as u32;
        }
        if let Some(v) = int(UNACKED_CAP_KEY, 8.0, 1024.0) {
            c.reliable_unacked_cap = v as usize * 1024;
        }
        if let Some(v) = int(ARENA_KEY, 64.0, 4096.0) {
            c.reliable_arena = v as usize * 1024;
        }
        if let Some(v) = flag(CC_ENABLED_KEY) {
            c.cc_enabled = v;
        }
        if let Some(v) = int(CC_QUEUE_DELAY_KEY, 5.0, 200.0) {
            c.cc_queue_delay_ms = v as u32;
        }
        if let Some(v) = int(MAX_CONNECTIONS_KEY, 1.0, 10_000.0) {
            c.max_connections = v as u32;
        }
        if let Some(v) = int(RECV_DATAGRAMS_KEY, 1000.0, 100_000.0) {
            c.recv_datagrams_per_s = v as u32;
            c.recv_burst = (v as u32 / 4).max(1);
        }
        if let Some(v) = int(UNCONFIRMED_IP_RATE_KEY, 100.0, 100_000.0) {
            c.io_unconfirmed_ip_per_s = v as u32;
        }
        if let Some(v) = int(UNCONFIRMED_IP_BURST_KEY, 40.0, 120.0) {
            c.io_unconfirmed_ip_burst = v as u32;
        }
        if let Some(v) = int(HANDSHAKES_KEY, 1.0, 1000.0) {
            c.handshakes_per_s = v as u32;
        }
        if let Some(v) = int(HANDSHAKE_BURST_KEY, 1.0, 1000.0) {
            c.handshake_burst = v as u32;
        }
        match get(IO_BACKEND_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("auto") => c.io_backend = IoBackend::Auto,
            Some("portable") => c.io_backend = IoBackend::Portable,
            Some("batched") => c.io_backend = IoBackend::Batched,
            Some("io_uring") => c.io_backend = IoBackend::IoUring,
            Some("rio") => c.io_backend = IoBackend::Rio,
            _ => {}
        }
        if let Some(v) = int(IO_THREADS_KEY, 0.0, MAX_IO_THREADS as f64) {
            c.io_threads = v as u32;
        }
        if let Some(v) = int(SOCKET_BUFFER_KEY, 64.0, 65_536.0) {
            c.socket_buffer = v as usize * 1024;
        }
        if let Some(v) = flag(DSCP_KEY) {
            c.dscp = v;
        }
        match get(CONDITIONER_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("none") => c.conditioner = None,
            Some(name) => c.conditioner = Some(name.to_string()),
            None => {}
        }
        if let Some(mode) = get(PACKET_LOG_KEY)
            .as_ref()
            .and_then(|v| v.as_str())
            .and_then(PacketLogMode::from_name)
        {
            c.packet_log = mode;
        }
        c
    }

    /// Reads the settings from live cvars.
    pub fn from_cvars(cvars: &CVarRegistry) -> Self {
        Self::from_settings(|key| cvars.get::<SettingValue>(key).ok())
    }

    /// The reliable unacked cap never exceeds the arena.
    pub(crate) fn unacked_cap(&self) -> usize {
        self.reliable_unacked_cap.min(self.reliable_arena)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_transport_session_caps_the_mtu_and_turns_discovery_off() {
        // TRAN-34: a 1,180-byte session lowers the 1,200 default and stops path MTU discovery.
        let config = web_transport_config(TransportConfig::default(), 1180).unwrap();
        assert_eq!((config.mtu, config.mtu_max), (1180, 1180));
        // A bigger session never raises the floor, and discovery stays off.
        let config = web_transport_config(TransportConfig::default(), 1400).unwrap();
        assert_eq!((config.mtu, config.mtu_max), (1200, 1200));
        // Past MAX_DATAGRAM the cap is MAX_DATAGRAM.
        let wide = TransportConfig {
            mtu: 1452,
            ..TransportConfig::default()
        };
        let config = web_transport_config(wide, 65_535).unwrap();
        assert_eq!((config.mtu, config.mtu_max), (1452, 1452));
        // Too small for a packet: refused.
        assert!(web_transport_config(TransportConfig::default(), MIN_WEB_DATAGRAM - 1).is_none());
        let floor = web_transport_config(TransportConfig::default(), MIN_WEB_DATAGRAM).unwrap();
        assert_eq!(floor.mtu, MIN_WEB_DATAGRAM as u16);
    }

    #[test]
    fn settings_are_read_by_key_and_bad_values_ignored() {
        let c = TransportConfig::from_settings(|key| match key {
            "net.mtu_floor" => Some(SettingValue::Int(1300)),
            "net.mtu_max" => Some(SettingValue::Int(1600)),
            "net.timeout_s" => Some(SettingValue::Int(500)),
            "net.cc.enabled" => Some(SettingValue::Bool(false)),
            "net.reliable_unacked_cap_kb" => Some(SettingValue::Int(32)),
            "net.io_backend" => Some(SettingValue::Text("rio".into())),
            "net.conditioner" => Some(SettingValue::Text("terrible".into())),
            "net.packet_log" => Some(SettingValue::Text("all".into())),
            "net.io_threads" => Some(SettingValue::Int(9)),
            "net.socket_buffer_kb" => Some(SettingValue::Int(512)),
            "net.dscp" => Some(SettingValue::Bool(false)),
            "net.recv_datagrams_per_s" => Some(SettingValue::Int(4000)),
            "net.io_unconfirmed_ip_per_s" => Some(SettingValue::Int(2500)),
            "net.io_unconfirmed_ip_burst" => Some(SettingValue::Int(500)),
            _ => None,
        });
        assert_eq!((c.recv_datagrams_per_s, c.recv_burst), (4000, 1000));
        // A burst past its range is ignored.
        assert_eq!(
            (c.io_unconfirmed_ip_per_s, c.io_unconfirmed_ip_burst),
            (2500, 60)
        );
        assert_eq!(c.mtu, 1300);
        assert_eq!(c.mtu_max, 1452, "out of range keeps the default");
        assert_eq!(c.timeout_s, 10);
        assert!(!c.cc_enabled);
        assert_eq!(c.reliable_unacked_cap, 32 * 1024);
        assert_eq!(c.conditioner.as_deref(), Some("terrible"));
        assert_eq!(c.packet_log, PacketLogMode::All);
        assert!(c.io_backend.resolve(EndpointRole::Server).is_err());
        assert_eq!(c.io_threads, 0, "out of range keeps the default");
        assert_eq!(c.socket_buffer, 512 * 1024);
        assert!(!c.dscp);
        let auto = IoBackend::Auto;
        assert_eq!(
            auto.resolve(EndpointRole::Client).unwrap(),
            IoBackend::Portable
        );
        assert_eq!(
            auto.resolve(EndpointRole::Server).unwrap(),
            IoBackend::Batched
        );
        assert_eq!(
            IoBackend::Batched.resolve(EndpointRole::Client).unwrap(),
            IoBackend::Portable,
            "clients always use portable sockets"
        );
        assert_eq!(
            IoBackend::Portable.resolve(EndpointRole::Server).unwrap(),
            IoBackend::Portable
        );
        let batched = TransportConfig::from_settings(|key| {
            (key == "net.io_backend").then(|| SettingValue::Text("batched".into()))
        });
        assert_eq!(batched.io_backend, IoBackend::Batched);
    }

    #[test]
    fn auto_threads_follow_max_connections() {
        assert_eq!(resolve_io_threads(0, 150, 16, true), 3);
        assert_eq!(resolve_io_threads(0, 1, 16, true), 1);
        assert_eq!(resolve_io_threads(0, 10_000, 16, true), 4);
        assert_eq!(resolve_io_threads(0, 65, 16, true), 2);
        assert_eq!(resolve_io_threads(0, 64, 16, true), 1);
        assert_eq!(
            resolve_io_threads(0, 150, 2, true),
            1,
            "below the CPU count"
        );
        assert_eq!(resolve_io_threads(0, 150, 1, true), 1);
        assert_eq!(
            resolve_io_threads(3, 150, 16, false),
            1,
            "no balancing, one thread"
        );
        assert_eq!(
            resolve_io_threads(2, 1, 16, true),
            2,
            "a set value is used as given"
        );
    }
}
