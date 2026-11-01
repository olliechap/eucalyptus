//! Transport settings, read from the `net.*` keys in `transport.settings.ron`.

use euc_reflect::settings::SettingValue;
use euc_reflect::CVarRegistry;

use crate::{PacketLogMode, TransportError};

pub const MTU_FLOOR_KEY: &str = "net.mtu_floor";
pub const MTU_MAX_KEY: &str = "net.mtu_max";
pub const TIMEOUT_KEY: &str = "net.timeout_s";
pub const KEEPALIVE_KEY: &str = "net.keepalive_ms";
pub const TOKEN_EXPIRY_KEY: &str = "net.token_expiry_s";
/// The `Session` setting that will turn on [`crate::CryptoConfig::insecure_dev`] once session
/// values exist (REFL-10, MCP-22). Transport never reads it from resolved settings, so no saved
/// value, remote config, player or agent can accept dev tokens.
#[cfg(feature = "tools")]
pub const ALLOW_INSECURE_KEY: &str = "net.allow_insecure";
pub const UNACKED_CAP_KEY: &str = "net.reliable_unacked_cap_kb";
pub const ARENA_KEY: &str = "net.reliable_arena_kb";
pub const CC_ENABLED_KEY: &str = "net.cc.enabled";
pub const CC_QUEUE_DELAY_KEY: &str = "net.cc.queue_delay_ms";
pub const MAX_CONNECTIONS_KEY: &str = "net.max_connections";
pub const IO_BACKEND_KEY: &str = "net.io_backend";
pub const CONDITIONER_KEY: &str = "net.conditioner";
pub const PACKET_LOG_KEY: &str = "net.packet_log";

/// How datagrams reach the OS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IoBackend {
    /// The best backend the platform has; the portable one today.
    Auto,
    /// Non-blocking `std` sockets through `euc_platform`, one datagram per call.
    Portable,
    /// Linux `io_uring` batching (phase 6).
    IoUring,
    /// Windows Registered IO (phase 6).
    Rio,
}

impl IoBackend {
    /// The backend this build uses for `self`, or an error for one not built yet.
    pub fn resolve(self) -> Result<IoBackend, TransportError> {
        match self {
            IoBackend::Auto | IoBackend::Portable => Ok(IoBackend::Portable),
            other => Err(TransportError::BackendUnavailable(other)),
        }
    }
}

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
            conditioner: None,
            packet_log: PacketLogMode::Server,
            default_send_budget: 128 * 1024,
            min_rto_ms: 33,
            handshake_resend_ms: 100,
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
        match get(IO_BACKEND_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("auto") => c.io_backend = IoBackend::Auto,
            Some("portable") => c.io_backend = IoBackend::Portable,
            Some("io_uring") => c.io_backend = IoBackend::IoUring,
            Some("rio") => c.io_backend = IoBackend::Rio,
            _ => {}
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
            _ => None,
        });
        assert_eq!(c.mtu, 1300);
        assert_eq!(c.mtu_max, 1452, "out of range keeps the default");
        assert_eq!(c.timeout_s, 10);
        assert!(!c.cc_enabled);
        assert_eq!(c.reliable_unacked_cap, 32 * 1024);
        assert_eq!(c.conditioner.as_deref(), Some("terrible"));
        assert_eq!(c.packet_log, PacketLogMode::All);
        assert!(c.io_backend.resolve().is_err());
        assert_eq!(IoBackend::Auto.resolve().unwrap(), IoBackend::Portable);
    }
}
