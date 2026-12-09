//! `net_*`: the transport's connections, stats, channel layout, conditioner profiles and packet
//! logs (TRAN-06). Every tool only reads; `net_packet_log` needs `capture`. It lives here behind
//! the `tools` feature; `euc_engine_mcp` registers it.
//!
//! A host that runs endpoints attaches each one by name with [`NetSurface::with_endpoint`]; the
//! engine's MCP server attaches none, so only `net_list_profiles` has something to show there.

use std::sync::{Arc, Mutex, MutexGuard};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

use crate::{
    dissect, logged_messages, Channel, ChannelId, ConnectionId, ConnectionState, Endpoint,
    PacketDir, PacketLogEntry, TransportStats, PACKET_LOG_WINDOW_US, PROFILES,
};

/// Reads the endpoints a host attached.
#[derive(Default)]
pub struct NetSurface {
    endpoints: Vec<(String, Arc<Mutex<Endpoint>>)>,
}

impl NetSurface {
    /// A surface with no endpoints.
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches `endpoint` as `name` (`server`, `client`, `client_2`, ...).
    pub fn with_endpoint(
        mut self,
        name: impl Into<String>,
        endpoint: Arc<Mutex<Endpoint>>,
    ) -> Self {
        self.endpoints.push((name.into(), endpoint));
        self
    }

    fn endpoint(&self, args: Args<'_>) -> Result<(&str, MutexGuard<'_, Endpoint>), ToolError> {
        let (name, endpoint) = match args.str("endpoint") {
            Some(name) => self
                .endpoints
                .iter()
                .find(|(n, _)| n == name)
                .ok_or_else(|| ToolError::not_found(format!("endpoint `{name}`"), self.names()))?,
            None => match self.endpoints.as_slice() {
                [one] => one,
                [] => {
                    return Err(ToolError::not_found(
                        "an endpoint",
                        "this host attached no transport endpoint",
                    ))
                }
                _ => {
                    return Err(ToolError::invalid(
                        "/endpoint",
                        format!("more than one endpoint: {}", self.names()),
                    ))
                }
            },
        };
        let guard = endpoint
            .lock()
            .map_err(|_| ToolError::failed(format!("endpoint `{name}` panicked while locked")))?;
        Ok((name.as_str(), guard))
    }

    fn names(&self) -> String {
        let names: Vec<&str> = self.endpoints.iter().map(|(n, _)| n.as_str()).collect();
        format!("endpoints: {}", names.join(", "))
    }
}

fn connection_arg(args: Args<'_>) -> Result<ConnectionId, ToolError> {
    let id = args
        .u64("connection")
        .ok_or_else(|| ToolError::invalid("/connection", "a connection id is required"))?;
    u32::try_from(id)
        .map(ConnectionId)
        .map_err(|_| ToolError::invalid("/connection", "not a connection id"))
}

fn state_name(state: ConnectionState) -> String {
    match state {
        ConnectionState::Connecting => "connecting".into(),
        ConnectionState::Challenged => "challenged".into(),
        ConnectionState::Connected => "connected".into(),
        ConnectionState::Disconnecting(r) => format!("disconnecting ({r:?})"),
        ConnectionState::Disconnected(r) => format!("disconnected ({r:?})"),
    }
}

fn kind_name(kind: Channel) -> &'static str {
    match kind {
        Channel::Unreliable => "unreliable",
        Channel::Sequenced => "sequenced",
        Channel::Reliable { ordered: true } => "reliable_ordered",
        Channel::Reliable { ordered: false } => "reliable_unordered",
    }
}

fn stats_json(s: &TransportStats, endpoint: &Endpoint) -> Value {
    let channels: Vec<Value> = endpoint
        .layout()
        .channels()
        .iter()
        .zip(&s.per_channel)
        .map(|(desc, c)| {
            json!({
                "name": desc.name,
                "messages_sent": c.messages_sent,
                "messages_received": c.messages_received,
                "bytes_sent": c.bytes_sent,
                "bytes_received": c.bytes_received,
                "dropped": c.dropped,
                "resends": c.resends,
            })
        })
        .collect();
    json!({
        "srtt_ms": s.srtt_ms,
        "rttvar_ms": s.rttvar_ms,
        "min_rtt_ms": s.min_rtt_ms,
        "jitter_ms": s.jitter_ms,
        "loss_ratio": s.loss_ratio,
        "send_bytes_per_sec": s.send_bytes_per_sec,
        "recv_bytes_per_sec": s.recv_bytes_per_sec,
        "available_bandwidth_bytes_per_sec": s.available_bandwidth_bytes_per_sec,
        "unacked_reliable_bytes": s.unacked_reliable_bytes,
        "mtu": s.mtu,
        "pmtu_probes_sent": s.pmtu_probes_sent,
        "pmtu_probes_lost": s.pmtu_probes_lost,
        "pmtu_fallbacks": s.pmtu_fallbacks,
        "malformed_packets": s.malformed_packets,
        "rate_limited_drops": s.rate_limited_drops,
        "packets_sent": s.packets_sent,
        "packets_received": s.packets_received,
        "packets_lost": s.packets_lost,
        "packets_acked": s.packets_acked,
        "bytes_sent": s.bytes_sent,
        "bytes_received": s.bytes_received,
        "wire_bytes_sent": s.wire_bytes_sent,
        "replays_rejected": s.replays_rejected,
        "congestion_cuts": s.congestion_cuts,
        "channels": channels,
    })
}

fn entry_json(e: &PacketLogEntry, endpoint: &Endpoint, bytes: bool) -> Value {
    let layout = endpoint.layout();
    let name = |c: ChannelId| {
        layout
            .get(c)
            .map_or_else(|| format!("ch{}", c.0), |d| d.name.clone())
    };
    let channels: Vec<Value> = e
        .channels
        .iter()
        .enumerate()
        .filter(|&(_, &n)| n > 0)
        .map(|(c, &n)| json!({ "channel": name(ChannelId(c as u8)), "messages": n }))
        .collect();
    let mut v = json!({
        "t_us": e.t_us,
        "dir": match e.dir {
            PacketDir::Sent => "sent",
            PacketDir::Received => "received",
        },
        "seq": e.seq,
        "size": e.size,
        "type": format!("{:?}", e.kind),
        "flags": e.flags,
        "channels": channels,
    });
    if let Some((ack, bits)) = e.acks {
        v["ack"] = json!(ack);
        v["ack_bits"] = json!(bits);
    }
    if bytes && !e.bytes().is_empty() {
        let hex: String = e.bytes().iter().map(|b| format!("{b:02x}")).collect();
        v["bytes_hex"] = json!(hex);
        v["messages"] = logged_messages(e, layout)
            .iter()
            .map(|m| {
                json!({
                    "channel": name(m.channel),
                    "id": m.id,
                    "fragment": m.fragment.map(|(i, c)| json!([i, c])),
                    "len": m.len,
                    "kept": m.kept,
                })
            })
            .collect();
    }
    v
}

/// `net_socket_info`'s socket fields (TRAN-27). An unavailable kernel count is null, never 0.
fn socket_json(info: &crate::SocketInfo, per_thread: &[Option<u64>]) -> Value {
    json!({
        "backend": format!("{:?}", info.backend).to_lowercase(),
        "threads": info.threads,
        "threads_alive": info.threads_alive,
        "send_buffer": info.send_buffer,
        "recv_buffer": info.recv_buffer,
        "send_buffer_granted": info.send_buffer_granted,
        "recv_buffer_granted": info.recv_buffer_granted,
        "dscp": info.dscp,
        "io_slots": info.io_slots,
        "os_dropped": info.os_dropped,
        "os_dropped_per_thread": per_thread,
        "io_source_drops": info.io_source_drops,
        "io_unconfirmed_drops": info.io_unconfirmed_drops,
        "io_unconfirmed_cap_drops": info.io_unconfirmed_cap_drops,
        "io_dropped": info.io_dropped,
        "io_truncated": info.io_truncated,
        "io_errors": info.io_errors,
        "send_dropped": info.send_dropped,
    })
}

fn endpoint_arg_schema() -> Value {
    json!({ "type": "string", "description": "The endpoint's name; optional when the host attached one." })
}

impl AgentSurface for NetSurface {
    fn namespace(&self) -> &'static str {
        "net"
    }

    fn summary(&self) -> &'static str {
        "The transport: connections and their stats, the channel layout, the conditioner profiles and each connection's packet log."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "net_list_connections",
                "List connections",
                "An endpoint's connections: id, client id, state, smoothed RTT, loss, send and receive rates and path MTU.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "endpoint": endpoint_arg_schema() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "net_stats",
                "Connection stats",
                "One connection's TransportStats: RTT, variance, jitter, loss, byte rates, available bandwidth, path MTU and probes, malformed and replayed packets, congestion cuts, and counters per channel.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "endpoint": endpoint_arg_schema(),
                    "connection": { "type": "integer", "minimum": 0, "maximum": u32::MAX }
                },
                "required": ["connection"],
                "additionalProperties": false
            }))
            .example("A server's first connection", json!({ "connection": 16384 })),
            ToolDesc::new(
                "net_channel_layout",
                "Channel layout",
                "An endpoint's channels in order (id, name, kind, priority, largest message), the named schemas its layout carries (such as euc.input, sorted by name), and the layout hash both ends compare at connect.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "endpoint": endpoint_arg_schema() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "net_socket_info",
                "Socket info",
                "An endpoint's sockets: backend, IO threads, the buffers the OS kept and granted, IO slots a thread, and every drop stage: the kernel's drops per IO thread and summed (os_dropped, null where the OS has no per-socket count), then the IO threads' per-source, unconfirmed-IP, unconfirmed-share, full-inbox and truncation drops, socket errors and send drops. Counters are cumulative since bind, endpoint-wide and unauthenticated (any peer can raise them), and part of no snapshot or state hash. A loopback or simulated endpoint has no sockets: `sockets` is null, with the reason.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "endpoint": endpoint_arg_schema() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "net_list_profiles",
                "Conditioner profiles",
                "The named network conditioner profiles net.conditioner accepts, with what each simulates.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"profiles": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "summary": {"type": "string"}}}}}, "required": ["profiles"]})),
            ToolDesc::new(
                "net_packet_log",
                "Packet log",
                "The last `seconds` (at most 2) of a connection's packet log, live or kept from when it closed: per packet the time, direction, sequence, size, type, flags, acks and messages per channel, plus the dissector's text. Headers only unless `bytes` is true, which adds the first 64 payload bytes and the messages read from them. The log holds no keys or token contents. Needs net.packet_log to keep a ring for that endpoint.",
                Permission::Capture,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "endpoint": endpoint_arg_schema(),
                    "connection": { "type": "integer", "minimum": 0, "maximum": u32::MAX },
                    "seconds": { "type": "number", "exclusiveMinimum": 0, "maximum": 2 },
                    "bytes": { "type": "boolean" }
                },
                "required": ["connection"],
                "additionalProperties": false
            }))
            .example("The last half second, headers only", json!({ "connection": 16384, "seconds": 0.5 }))
            .example("With payload bytes", json!({ "endpoint": "server", "connection": 16384, "bytes": true })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "net_list_profiles" => json!({
                "profiles": PROFILES
                    .iter()
                    .map(|(name, summary)| json!({ "name": name, "summary": summary }))
                    .collect::<Vec<_>>()
            }),
            "net_list_connections" => {
                let (name, endpoint) = self.endpoint(args)?;
                let connections: Vec<Value> = endpoint
                    .connections()
                    .map(|c| {
                        let s = c.stats();
                        json!({
                            "id": c.id().0,
                            "client_id": c.client_id().0,
                            "state": state_name(c.state()),
                            "srtt_ms": s.srtt_ms,
                            "loss": s.loss_ratio,
                            "send_bps": s.send_bytes_per_sec,
                            "recv_bps": s.recv_bytes_per_sec,
                            "mtu": c.mtu(),
                            "packet_log": c.packet_log().is_some(),
                        })
                    })
                    .collect();
                json!({
                    "endpoint": name,
                    "role": format!("{:?}", endpoint.role()).to_lowercase(),
                    "connections": connections,
                })
            }
            "net_socket_info" => {
                let (name, endpoint) = self.endpoint(args)?;
                match endpoint.socket_info() {
                    None => json!({
                        "endpoint": name,
                        "sockets": null,
                        "reason": "a loopback or simulated endpoint has no OS sockets",
                    }),
                    Some(info) => {
                        let mut per = [None; crate::config::MAX_IO_THREADS];
                        let n = endpoint.os_dropped_per_thread(&mut per);
                        json!({
                            "endpoint": name,
                            "sockets": socket_json(&info, &per[..n]),
                        })
                    }
                }
            }
            "net_stats" => {
                let id = connection_arg(args)?;
                let (_, endpoint) = self.endpoint(args)?;
                let conn = endpoint.connection(id).ok_or_else(|| {
                    ToolError::not_found(
                        format!("connection {}", id.0),
                        "net_list_connections lists them",
                    )
                })?;
                stats_json(conn.stats(), &endpoint)
            }
            "net_channel_layout" => {
                let (name, endpoint) = self.endpoint(args)?;
                let layout = endpoint.layout();
                let channels: Vec<Value> = layout
                    .channels()
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        json!({
                            "id": i,
                            "name": c.name,
                            "kind": kind_name(c.kind),
                            "priority": c.priority,
                            "max_bytes": c.max_message_bytes,
                        })
                    })
                    .collect();
                let schemas: Vec<Value> = layout
                    .schemas()
                    .iter()
                    .map(|(name, hash)| json!({ "name": name, "hash": format!("{hash:#018x}") }))
                    .collect();
                json!({
                    "endpoint": name,
                    "channels": channels,
                    "schemas": schemas,
                    "layout_hash": format!("{:#018x}", layout.layout_hash()),
                })
            }
            "net_packet_log" => {
                let id = connection_arg(args)?;
                let seconds = args.f64("seconds").unwrap_or(2.0);
                if !(seconds > 0.0 && seconds <= 2.0) {
                    return Err(ToolError::invalid("/seconds", "between 0 and 2 seconds"));
                }
                let bytes = args.bool("bytes").unwrap_or(false);
                let window = ((seconds * 1e6) as u64).min(PACKET_LOG_WINDOW_US);
                let (name, endpoint) = self.endpoint(args)?;
                let dump = endpoint.packet_log(id, window).ok_or_else(|| {
                    ToolError::not_found(
                        format!("a packet log for connection {}", id.0),
                        "net.packet_log keeps none for this endpoint, or the connection is unknown",
                    )
                })?;
                let entries: Vec<Value> = dump
                    .entries
                    .iter()
                    .map(|e| entry_json(e, &endpoint, bytes))
                    .collect();
                json!({
                    "endpoint": name,
                    "connection": id.0,
                    "layout_hash": format!("{:#018x}", dump.layout_hash),
                    "entries": entries,
                    "text": dissect(&dump, endpoint.layout()),
                })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(ToolOutput::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ChannelLayout, ClientId, ConnectToken, EndpointDesc, Key, LoopbackNet, NetInstant,
        PacketLogMode, TokenMinter, TokenParams, TransportEvents, USER_DATA_BYTES,
    };
    use euc_agent_surface::{check_contract, Grants, Registry};
    use std::net::SocketAddr;

    const PROTOCOL: u64 = 7;

    fn layout() -> ChannelLayout {
        ChannelLayout::builder()
            .channel("input", Channel::Unreliable, 10)
            .channel("events", Channel::Reliable { ordered: true }, 6)
            .build()
            .unwrap()
    }

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    /// The online-services join token carried as `user_data`: 256 distinct bytes.
    fn join_token() -> [u8; USER_DATA_BYTES] {
        std::array::from_fn(|i| (i as u8).wrapping_mul(167).wrapping_add(91))
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Whether `text` holds any 16 bytes in a row of `secret`, raw or as lower-case hex.
    fn holds_secret(text: &str, secret: &[u8]) -> bool {
        let n = secret.len().min(16);
        secret
            .windows(n)
            .any(|w| text.as_bytes().windows(n).any(|x| x == w) || text.contains(&hex(w)))
    }

    fn token(server_key: &Key, now: NetInstant) -> ConnectToken {
        TokenMinter::new(PROTOCOL, *server_key)
            .mint(TokenParams {
                client_id: ClientId(9),
                server_addrs: vec![addr(1)],
                created: now.as_secs(),
                expires: now.as_secs() + 30,
                timeout_s: 0,
                user_data: join_token(),
                client_to_server_key: Key::derive("c2s", b"surface"),
                server_to_client_key: Key::derive("s2c", b"surface"),
                nonce: [3; 24],
            })
            .unwrap()
    }

    /// A connected server and client, each attached, after some traffic on both channels.
    fn session() -> (Arc<Mutex<Endpoint>>, Arc<Mutex<Endpoint>>, ConnectionId) {
        let net = LoopbackNet::new();
        let key = Key::derive("surface", b"server");
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), key);
        sdesc.config.packet_log = PacketLogMode::Server;
        let mut server = Endpoint::loopback(sdesc, &net, addr(1)).unwrap();
        let mut client =
            Endpoint::loopback(EndpointDesc::client(PROTOCOL, layout()), &net, addr(2)).unwrap();
        let mut now = NetInstant::from_secs(1_000);
        let cid = client.connect(now, token(&key, now)).unwrap();
        let mut events = TransportEvents::default();
        for i in 0..30u8 {
            now = now.add_millis(10);
            if client.connection(cid).is_some_and(|c| c.is_connected()) {
                let c = client.connection_mut(cid).unwrap();
                c.send(ChannelId(0), &[i; 8]).unwrap();
                c.send(ChannelId(1), b"hello").unwrap();
            }
            client.flush(now).unwrap();
            server.poll(now, &mut events).unwrap();
            server.flush(now).unwrap();
            client.poll(now, &mut events).unwrap();
        }
        let sid = server.connections().next().unwrap().id();
        (
            Arc::new(Mutex::new(server)),
            Arc::new(Mutex::new(client)),
            sid,
        )
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    fn registry() -> (Registry, ConnectionId) {
        let (server, client, sid) = session();
        let mut registry = Registry::new(Grants::all());
        registry
            .register(
                NetSurface::new()
                    .with_endpoint("server", server)
                    .with_endpoint("client", client),
            )
            .unwrap();
        (registry, sid)
    }

    #[test]
    fn every_tool_keeps_its_contract() {
        for tool in NetSurface::new().tools() {
            assert!(check_contract(&tool).is_empty(), "{}", tool.name);
            assert!(tool.name.starts_with("net_"));
        }
    }

    #[test]
    fn channel_layout_lists_the_schemas() {
        let schemas = ChannelLayout::builder()
            .channel("input", Channel::Unreliable, 10)
            .schema("game.rules", 2)
            .schema("euc.input", 0x8363_f601_ab5d_c31f)
            .build()
            .unwrap();
        let net = LoopbackNet::new();
        let endpoint = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, schemas.clone()),
            &net,
            addr(3),
        )
        .unwrap();
        let endpoint = Arc::new(Mutex::new(endpoint));
        let mut registry = Registry::new(Grants::all());
        registry
            .register(NetSurface::new().with_endpoint("client", endpoint))
            .unwrap();
        let layout = call(&mut registry, "net_channel_layout", json!({})).unwrap();
        assert_eq!(
            layout["schemas"],
            json!([
                { "name": "euc.input", "hash": "0x8363f601ab5dc31f" },
                { "name": "game.rules", "hash": "0x0000000000000002" }
            ])
        );
        assert_eq!(
            layout["layout_hash"],
            format!("{:#018x}", schemas.layout_hash())
        );
    }

    /// TRAN-27: on loopback there are no sockets, which is a result, not an error.
    #[test]
    fn socket_info_on_loopback_has_no_sockets() {
        let (mut registry, _) = registry();
        let info = call(
            &mut registry,
            "net_socket_info",
            json!({ "endpoint": "server" }),
        )
        .unwrap();
        assert_eq!(info["sockets"], Value::Null);
        assert!(info["reason"].as_str().unwrap().contains("loopback"));
    }

    /// TRAN-27: a batched server reports every drop stage, the kernel's per thread and summed;
    /// an unavailable count is null, never 0.
    #[test]
    fn socket_info_reports_a_batched_servers_drop_stages() {
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), Key([3; 32]));
        desc.config.io_backend = crate::IoBackend::Batched;
        desc.config.io_threads = 1;
        let server = Endpoint::bind_udp(desc, addr(0)).unwrap();
        let mut registry = Registry::new(Grants::all());
        registry
            .register(NetSurface::new().with_endpoint("server", Arc::new(Mutex::new(server))))
            .unwrap();
        let out = call(&mut registry, "net_socket_info", json!({})).unwrap();
        let s = &out["sockets"];
        assert_eq!(s["backend"], "batched");
        assert_eq!(s["threads"], 1);
        assert!(s["io_slots"].as_u64().unwrap() >= 1024);
        assert!(s["recv_buffer_granted"].as_u64().unwrap() > 0);
        for key in [
            "io_source_drops",
            "io_unconfirmed_drops",
            "io_unconfirmed_cap_drops",
            "io_dropped",
            "io_truncated",
            "io_errors",
            "send_dropped",
        ] {
            assert_eq!(s[key], 0, "{key}");
        }
        let per = s["os_dropped_per_thread"].as_array().unwrap();
        assert_eq!(per.len(), 1);
        if cfg!(any(target_os = "linux", target_os = "android")) {
            assert_eq!(s["os_dropped"], 0);
            assert_eq!(per[0], 0);
        } else {
            assert_eq!(s["os_dropped"], Value::Null, "null, never 0");
            assert_eq!(per[0], Value::Null);
        }
    }

    /// TRAN-27: where the OS has no kernel count, the tool says null, never 0, summed and per
    /// thread.
    #[test]
    fn an_unavailable_kernel_count_is_null_never_0() {
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), Key([3; 32]));
        desc.config.io_backend = crate::IoBackend::Batched;
        desc.config.io_threads = 1;
        let server = Endpoint::bind_udp(desc, addr(0)).unwrap();
        let mut info = server.socket_info().unwrap();
        info.os_dropped = None;
        let s = socket_json(&info, &[None, Some(3)]);
        assert_eq!(s["os_dropped"], Value::Null);
        assert_eq!(s["os_dropped_per_thread"], json!([null, 3]));
        info.os_dropped = Some(5);
        assert_eq!(socket_json(&info, &[Some(5)])["os_dropped"], 5);
    }

    #[test]
    fn connections_stats_and_layout_read_the_endpoint() {
        let (mut registry, sid) = registry();
        let list = call(
            &mut registry,
            "net_list_connections",
            json!({ "endpoint": "server" }),
        )
        .unwrap();
        let conns = list["connections"].as_array().unwrap();
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0]["id"], sid.0);
        assert_eq!(conns[0]["client_id"], 9);
        assert_eq!(conns[0]["state"], "connected");
        assert_eq!(conns[0]["packet_log"], true);
        let stats = call(
            &mut registry,
            "net_stats",
            json!({ "endpoint": "server", "connection": sid.0 }),
        )
        .unwrap();
        assert!(stats["packets_received"].as_u64().unwrap() > 20);
        assert_eq!(stats["channels"][1]["name"], "events");
        assert!(stats["channels"][1]["messages_received"].as_u64().unwrap() > 20);
        let layout = call(
            &mut registry,
            "net_channel_layout",
            json!({ "endpoint": "client" }),
        )
        .unwrap();
        assert_eq!(layout["channels"][1]["kind"], "reliable_ordered");
        assert_eq!(
            layout["schemas"],
            json!([]),
            "a layout with none lists none"
        );
        assert_eq!(
            layout["layout_hash"],
            format!("{:#018x}", super::tests::layout().layout_hash())
        );
        let profiles = call(&mut registry, "net_list_profiles", json!({})).unwrap();
        assert_eq!(
            profiles["profiles"].as_array().unwrap().len(),
            PROFILES.len()
        );
    }

    #[test]
    fn the_packet_log_tool_reads_headers_and_optionally_bytes() {
        let (mut registry, sid) = registry();
        let log = call(
            &mut registry,
            "net_packet_log",
            json!({ "endpoint": "server", "connection": sid.0 }),
        )
        .unwrap();
        let entries = log["entries"].as_array().unwrap();
        assert!(entries.len() > 20);
        assert!(entries.iter().all(|e| e.get("bytes_hex").is_none()));
        assert!(entries
            .iter()
            .any(|e| e["type"] == "Payload" && e["dir"] == "received"));
        assert!(log["text"].as_str().unwrap().contains("events id"));
        let with = call(
            &mut registry,
            "net_packet_log",
            json!({ "endpoint": "server", "connection": sid.0, "seconds": 0.1, "bytes": true }),
        )
        .unwrap();
        let entries = with["entries"].as_array().unwrap();
        let payload = entries.iter().find(|e| e["type"] == "Payload").unwrap();
        assert!(payload["bytes_hex"].as_str().unwrap().len() > 10);
        assert!(payload["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["channel"] == "events"));
        assert!(entries.len() < log["entries"].as_array().unwrap().len());
    }

    #[test]
    fn tool_output_never_holds_keys_or_token_contents() {
        let (mut registry, sid) = registry();
        let key = Key::derive("surface", b"server");
        let sealed = token(&key, NetInstant::from_secs(1_000)).private_sealed;
        let secrets: [&[u8]; 5] = [
            &Key::derive("c2s", b"surface").0,
            &Key::derive("s2c", b"surface").0,
            &key.0,
            &sealed[..],
            &join_token(),
        ];
        let mut outputs = Vec::new();
        for (tool, args) in [
            ("net_list_connections", json!({ "endpoint": "server" })),
            ("net_list_connections", json!({ "endpoint": "client" })),
            (
                "net_stats",
                json!({ "endpoint": "server", "connection": sid.0 }),
            ),
            (
                "net_packet_log",
                json!({ "endpoint": "server", "connection": sid.0 }),
            ),
            (
                "net_packet_log",
                json!({ "endpoint": "server", "connection": sid.0, "bytes": true }),
            ),
        ] {
            outputs.push(call(&mut registry, tool, args).unwrap().to_string());
        }
        // The scan can fail: the game payload `hello` is in the bytes as hex.
        assert!(outputs[4].contains(&hex(b"hello")));
        for out in &outputs {
            for secret in secrets {
                assert!(!holds_secret(out, secret), "a tool returned secret bytes");
            }
        }
    }

    #[test]
    fn bad_arguments_are_refused() {
        let (mut registry, sid) = registry();
        // Two endpoints: one must be named.
        assert!(call(&mut registry, "net_list_connections", json!({})).is_err());
        assert!(call(
            &mut registry,
            "net_channel_layout",
            json!({ "endpoint": "relay" })
        )
        .is_err());
        assert!(call(
            &mut registry,
            "net_stats",
            json!({ "endpoint": "server", "connection": 12345 })
        )
        .is_err());
        // The client keeps no log under the default `server` mode.
        assert!(call(
            &mut registry,
            "net_packet_log",
            json!({ "endpoint": "client", "connection": sid.0 })
        )
        .is_err());
        assert!(call(
            &mut registry,
            "net_packet_log",
            json!({ "endpoint": "server", "connection": sid.0, "seconds": 3 })
        )
        .is_err());
        let mut empty = Registry::new(Grants::all());
        empty.register(NetSurface::new()).unwrap();
        assert!(call(&mut empty, "net_list_connections", json!({})).is_err());
        assert!(call(&mut empty, "net_list_profiles", json!({})).is_ok());
    }
}
