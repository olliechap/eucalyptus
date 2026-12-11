//! The `euc.net.transport.*` metrics transport registers with diagnostics.

use euc_diagnostics::MetricDesc;

pub const PACKETS_SENT: &str = "euc.net.transport.packets_sent";
pub const PACKETS_RECEIVED: &str = "euc.net.transport.packets_received";
pub const BYTES_SENT: &str = "euc.net.transport.bytes_sent";
pub const BYTES_RECEIVED: &str = "euc.net.transport.bytes_received";
pub const PACKETS_LOST: &str = "euc.net.transport.packets_lost";
pub const RESENDS: &str = "euc.net.transport.resends";
pub const MALFORMED: &str = "euc.net.transport.malformed_packets";
pub const RATE_LIMITED: &str = "euc.net.transport.rate_limited_drops";
pub const HANDSHAKES_REFUSED: &str = "euc.net.transport.handshakes_refused";
pub const CONNECTIONS: &str = "euc.net.transport.connections";
pub const SRTT_US: &str = "euc.net.transport.srtt_us";
pub const JITTER_US: &str = "euc.net.transport.jitter_us";
pub const LOSS_PERMILLE: &str = "euc.net.transport.loss_permille";
pub const SEND_RATE: &str = "euc.net.transport.send_bytes_per_sec";
pub const RECV_RATE: &str = "euc.net.transport.recv_bytes_per_sec";
pub const IO_DROPPED: &str = "euc.net.transport.io_dropped";
pub const TOKEN_CACHE_FULL: &str = "euc.net.transport.token_cache_full";
pub const LAYOUT_MISMATCH: &str = "euc.net.transport.layout_mismatch";
pub const IO_THREADS_ALIVE: &str = "euc.net.transport.io_threads_alive";
pub const RELAY_FRAMES: &str = "euc.net.transport.relay_frames";
pub const RELAY_UNTRUSTED: &str = "euc.net.transport.relay_untrusted";
pub const RELAY_MALFORMED: &str = "euc.net.transport.relay_malformed";
pub const RELAY_PEER_CHANGED: &str = "euc.net.transport.relay_peer_changed";

/// Every metric an endpoint publishes. Gauges average over connected connections, except the
/// rates and the connection count, which sum.
pub const TRANSPORT_METRICS: &[MetricDesc] = &[
    MetricDesc::counter(
        PACKETS_SENT,
        "count",
        "Datagrams sent, handshakes included.",
    ),
    MetricDesc::counter(
        PACKETS_RECEIVED,
        "count",
        "Datagrams received, before any check.",
    ),
    MetricDesc::counter(BYTES_SENT, "bytes", "UDP payload bytes sent."),
    MetricDesc::counter(BYTES_RECEIVED, "bytes", "UDP payload bytes received."),
    MetricDesc::counter(PACKETS_LOST, "count", "Sent packets never acked."),
    MetricDesc::counter(RESENDS, "count", "Reliable fragments sent again."),
    MetricDesc::counter(
        MALFORMED,
        "count",
        "Datagrams that failed to parse or authenticate.",
    ),
    MetricDesc::counter(
        RATE_LIMITED,
        "count",
        "Handshake datagrams dropped by the per-address limit.",
    ),
    MetricDesc::counter(
        HANDSHAKES_REFUSED,
        "count",
        "Tokens refused and handshakes denied.",
    ),
    MetricDesc::gauge(CONNECTIONS, "count", "Connected connections."),
    MetricDesc::gauge(SRTT_US, "us", "Mean smoothed round trip."),
    MetricDesc::gauge(JITTER_US, "us", "Mean one-way jitter."),
    MetricDesc::gauge(LOSS_PERMILLE, "permille", "Mean packet loss over 5 s."),
    MetricDesc::gauge(SEND_RATE, "bytes/s", "Total send rate."),
    MetricDesc::gauge(RECV_RATE, "bytes/s", "Total receive rate."),
    MetricDesc::counter(
        IO_DROPPED,
        "count",
        "Datagrams a server's network IO threads dropped because an inbox was full.",
    ),
    MetricDesc::counter(
        TOKEN_CACHE_FULL,
        "count",
        "Handshakes denied because the used-token cache was full of unexpired ids.",
    ),
    MetricDesc::counter(
        LAYOUT_MISMATCH,
        "count",
        "Handshakes denied because the client's channel layout or a schema differs (INPUT-09).",
    ),
    MetricDesc::counter(
        RELAY_FRAMES,
        "count",
        "Relay frames from a trusted WebTransport gateway passed on (TRAN-35).",
    ),
    MetricDesc::counter(
        RELAY_UNTRUSTED,
        "count",
        "Relay-tagged datagrams from a source not in net.trusted_gateways, dropped as foreign.",
    ),
    MetricDesc::counter(
        RELAY_MALFORMED,
        "count",
        "Datagrams from a trusted gateway that were not a well-formed frame, dropped.",
    ),
    MetricDesc::counter(
        RELAY_PEER_CHANGED,
        "count",
        "Relayed datagrams naming another player than their connection's, dropped.",
    ),
    MetricDesc::gauge(
        IO_THREADS_ALIVE,
        "count",
        "A server's network IO threads still running.",
    ),
];
