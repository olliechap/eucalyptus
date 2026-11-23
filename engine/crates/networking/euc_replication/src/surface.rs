//! `repl_*`: the replication server's registry, clients, relevancy and bandwidth (REPL-11). Every
//! tool only reads and needs `world.read`. It lives here behind the `tools` feature;
//! `euc_engine_mcp` registers it.
//!
//! A host that runs a replication server attaches it by name with [`ReplSurface::with_server`]
//! (the plugin's [`crate::ReplicationPlugin::server`]); the engine's MCP server attaches none.
//! Bandwidth is what each client's snapshot bodies carried, averaged over its sends.

use std::sync::{Arc, Mutex, MutexGuard};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_math::WorldPos;
use euc_transport::ConnectionId;
use serde_json::{json, Value};

use crate::{
    ByteCount, EntityBytes, NetEntity, RelevancyExplanation, RelevancyMode, RelevancyVerdict,
    ReplicationServer, TOP_ENTITIES,
};

/// The most entities `repl_client_view` lists when the call names no limit.
const DEFAULT_LIMIT: u64 = 64;

/// Reads the replication servers a host attached.
#[derive(Default)]
pub struct ReplSurface {
    servers: Vec<(String, Arc<Mutex<ReplicationServer>>)>,
}

impl ReplSurface {
    /// A surface with no servers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches `server` as `name` (`server`, `shard_2`, ...).
    pub fn with_server(
        mut self,
        name: impl Into<String>,
        server: Arc<Mutex<ReplicationServer>>,
    ) -> Self {
        self.servers.push((name.into(), server));
        self
    }

    fn server(
        &self,
        args: Args<'_>,
    ) -> Result<(&str, MutexGuard<'_, ReplicationServer>), ToolError> {
        let (name, server) = match args.str("server") {
            Some(name) => self
                .servers
                .iter()
                .find(|(n, _)| n == name)
                .ok_or_else(|| ToolError::not_found(format!("server `{name}`"), self.names()))?,
            None => match self.servers.as_slice() {
                [one] => one,
                [] => {
                    return Err(ToolError::not_found(
                        "a replication server",
                        "this host attached no replication server",
                    ))
                }
                _ => {
                    return Err(ToolError::invalid(
                        "/server",
                        format!("more than one server: {}", self.names()),
                    ))
                }
            },
        };
        let guard = server
            .lock()
            .map_err(|_| ToolError::failed(format!("server `{name}` panicked while locked")))?;
        Ok((name.as_str(), guard))
    }

    fn names(&self) -> String {
        let names: Vec<&str> = self.servers.iter().map(|(n, _)| n.as_str()).collect();
        format!("servers: {}", names.join(", "))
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

fn net_arg(args: Args<'_>) -> Result<NetEntity, ToolError> {
    let bits = args
        .u64("net_entity")
        .ok_or_else(|| ToolError::invalid("/net_entity", "a net entity is required"))?;
    u32::try_from(bits)
        .map(NetEntity::from_bits)
        .map_err(|_| ToolError::invalid("/net_entity", "not a net entity's bits"))
}

fn unknown_connection(id: ConnectionId) -> ToolError {
    ToolError::not_found(
        format!("connection {}", id.0),
        "repl_clients lists the server's connections",
    )
}

fn pos(p: Option<WorldPos>) -> Value {
    p.map_or(Value::Null, |p| json!([p.0.x, p.0.y, p.0.z]))
}

fn net_json(net: NetEntity) -> Value {
    json!({ "bits": net.to_bits(), "index": net.index(), "generation": net.generation() })
}

fn mode_name(mode: RelevancyMode) -> &'static str {
    match mode {
        RelevancyMode::Spatial => "spatial",
        RelevancyMode::Everyone => "everyone",
    }
}

fn counts(list: &[ByteCount]) -> Value {
    list.iter()
        .map(|c| json!({ "name": c.name, "bytes_per_s": c.bytes }))
        .collect()
}

/// Adds `from` into `into` by name, keeping `into` sorted largest first, then by name.
fn merge(into: &mut Vec<ByteCount>, from: &[ByteCount]) {
    for c in from {
        match into.iter_mut().find(|i| i.name == c.name) {
            Some(i) => i.bytes = i.bytes.saturating_add(c.bytes),
            None => into.push(c.clone()),
        }
    }
    into.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
}

fn explanation_json(net: NetEntity, e: &RelevancyExplanation) -> Value {
    let mut reasons: Vec<String> = Vec::new();
    if e.forced {
        reasons.push("forced relevant to this client".into());
    }
    if e.owned_by_client {
        reasons.push("owned by this client, of a class always relevant to its owner".into());
    }
    if e.mode == RelevancyMode::Spatial && e.global {
        reasons.push(format!("class `{}` is global", e.class));
    }
    match (e.distance_m, e.mode) {
        (_, m) if m != RelevancyMode::Spatial => {
            reasons.push("relevancy mode is everyone: every entity is relevant".into())
        }
        (Some(d), _) if d <= e.enter_radius_m => reasons.push(format!(
            "{d:.1} m from the view, inside the class radius {:.1} m",
            e.enter_radius_m
        )),
        (Some(d), _) if d <= e.stay_radius_m => reasons.push(format!(
            "{d:.1} m from the view, outside the radius {:.1} m but inside the stay radius {:.1} m",
            e.enter_radius_m, e.stay_radius_m
        )),
        (Some(d), _) => reasons.push(format!(
            "{d:.1} m from the view, outside the stay radius {:.1} m",
            e.stay_radius_m
        )),
        (None, _) if e.view.is_none() => reasons.push("the client has no view point".into()),
        (None, _) => reasons.push("the entity has no origin".into()),
    }
    if let Some(t) = e.grace_until_tick {
        reasons.push(format!("in grace until tick {t}"));
    }
    if !e.relevant && !e.policies.is_empty() {
        reasons.push(format!(
            "a policy may have dropped it: {}",
            e.policies.join(", ")
        ));
    }
    json!({
        "net_entity": net_json(net),
        "relevant": e.relevant,
        "mode": mode_name(e.mode),
        "class": e.class,
        "global": e.global,
        "owner": e.owner.map(|c| c.0),
        "owned_by_client": e.owned_by_client,
        "forced": e.forced,
        "origin": pos(e.origin),
        "view": pos(e.view),
        "distance_m": e.distance_m,
        "enter_radius_m": e.enter_radius_m,
        "stay_radius_m": e.stay_radius_m,
        "grace_until_tick": e.grace_until_tick,
        "weight": e.weight,
        "policies": e.policies,
        "reasons": reasons,
    })
}

fn server_arg_schema() -> Value {
    json!({ "type": "string", "description": "The server's name; optional when the host attached one." })
}

fn connection_schema() -> Value {
    json!({ "type": "integer", "minimum": 0, "maximum": u32::MAX })
}

impl AgentSurface for ReplSurface {
    fn namespace(&self) -> &'static str {
        "repl"
    }

    fn summary(&self) -> &'static str {
        "Replication: the registry's schema, each client's relevancy, priorities and bandwidth, and why an entity is or is not relevant to a client."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "repl_registry",
                "Replication registry",
                "The server's ReplicationRegistry::export_schema(): the schema and class table hashes, every replicated component (net id, name, stream, condition, priority, rate, profile) and every class.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "server": server_arg_schema() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "repl_clients",
                "Replication clients",
                "Each connection's relevant entity count, bytes and entities sent a second, budget saturation (the fraction of sends that hit the byte budget) and mean staleness of what it waits for.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "server": server_arg_schema() },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "repl_client_view",
                "Client relevancy",
                "One client's view point, team and relevant entities as of the last send, nearest first: per entity its class, distance, priority weight, forced and grace state, and the tick of the newest state the client has or has in flight. `limit` caps the list (64 by default).",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "server": server_arg_schema(),
                    "connection": connection_schema(),
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100000 }
                },
                "required": ["connection"],
                "additionalProperties": false
            }))
            .example("The first client's nearest 20", json!({ "connection": 16384, "limit": 20 })),
            ToolDesc::new(
                "repl_bandwidth",
                "Replication bandwidth",
                "Snapshot bytes a second by class and by component, largest first, and the 20 entities with the most bytes (`net_entity` as bits), for one connection or summed over every client.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "server": server_arg_schema(),
                    "connection": connection_schema()
                },
                "additionalProperties": false
            }))
            .example("Every client", json!({}))
            .example("One client", json!({ "connection": 16384 })),
            ToolDesc::new(
                "repl_explain_relevancy",
                "Explain relevancy",
                "Why one entity is or is not relevant to one client as of the last send: the mode, its class and radii, the distance from the client's view, ownership, forcing, grace, its priority weight, the policies that judge it, and the reasons in words. `net_entity` is the entity's bits (generation << 22 | index).",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "server": server_arg_schema(),
                    "connection": connection_schema(),
                    "net_entity": { "type": "integer", "minimum": 0, "maximum": u32::MAX }
                },
                "required": ["connection", "net_entity"],
                "additionalProperties": false
            }))
            .example("Entity 3 for the first client", json!({ "connection": 16384, "net_entity": 3 })),
            ToolDesc::new(
                "repl_last_verdict",
                "Last relevancy verdict",
                "The last verdict a relevancy policy gave one entity for one client: keep, drop or a priority scale, the policy that gave it and the tick of that pass. `net_entity` is the entity's bits (generation << 22 | index). An entity no policy has judged for the client is not found.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "server": server_arg_schema(),
                    "connection": connection_schema(),
                    "net_entity": { "type": "integer", "minimum": 0, "maximum": u32::MAX }
                },
                "required": ["connection", "net_entity"],
                "additionalProperties": false
            }))
            .example("Entity 3 for the first client", json!({ "connection": 16384, "net_entity": 3 })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "repl_registry" => {
                let (name, server) = self.server(args)?;
                let mut schema = server.registry().export_schema();
                schema["server"] = json!(name);
                schema
            }
            "repl_clients" => {
                let (name, server) = self.server(args)?;
                let clients: Vec<Value> = server
                    .clients()
                    .filter_map(|c| {
                        let s = server.client_stats(c)?;
                        Some(json!({
                            "connection": c.0,
                            "relevant": s.relevant_entities,
                            "bytes_per_s": s.bytes_per_s,
                            "sent_entities_per_s": s.sent_entities_per_s,
                            "saturation": s.budget_saturation,
                            "staleness_ms": s.mean_staleness_ms,
                        }))
                    })
                    .collect();
                json!({
                    "server": name,
                    "mode": mode_name(server.relevancy_mode()),
                    "last_send_tick": server.last_send_tick(),
                    "clients": clients,
                })
            }
            "repl_client_view" => {
                let id = connection_arg(args)?;
                let limit = args.u64("limit").unwrap_or(DEFAULT_LIMIT) as usize;
                let (name, server) = self.server(args)?;
                let view = server
                    .client_view(id)
                    .ok_or_else(|| unknown_connection(id))?;
                let mut rows: Vec<(f64, Value)> = view
                    .relevant()
                    .iter()
                    .filter_map(|&net| {
                        let e = server.explain_relevancy(id, net)?;
                        let row = json!({
                            "net_entity": net_json(net),
                            "class": e.class,
                            "distance_m": e.distance_m,
                            "weight": e.weight,
                            "forced": e.forced,
                            "grace_until_tick": e.grace_until_tick,
                            "baseline_tick": server.covered_tick(id, net),
                        });
                        Some((e.distance_m.unwrap_or(f64::INFINITY), row))
                    })
                    .collect();
                rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                let total = rows.len();
                rows.truncate(limit);
                json!({
                    "server": name,
                    "connection": id.0,
                    "view": pos(view.view_position()),
                    "team": view.team().map(|t| t.0),
                    "relevant_total": total,
                    "relevant": rows.into_iter().map(|r| r.1).collect::<Vec<_>>(),
                })
            }
            "repl_bandwidth" => {
                let one = match args.u64("connection") {
                    Some(_) => Some(connection_arg(args)?),
                    None => None,
                };
                let (name, server) = self.server(args)?;
                let mut by_class = Vec::new();
                let mut by_component = Vec::new();
                let mut by_entity: Vec<EntityBytes> = Vec::new();
                let mut total = 0u32;
                let conns: Vec<ConnectionId> = match one {
                    Some(id) => vec![id],
                    None => server.clients().collect(),
                };
                for c in conns {
                    let s = server
                        .client_stats(c)
                        .ok_or_else(|| unknown_connection(c))?;
                    total = total.saturating_add(s.bytes_per_s);
                    merge(&mut by_class, &s.bytes_by_class);
                    merge(&mut by_component, &s.bytes_by_component);
                    for e in &s.bytes_by_entity_top20 {
                        match by_entity.iter_mut().find(|i| i.net == e.net) {
                            Some(i) => i.bytes = i.bytes.saturating_add(e.bytes),
                            None => by_entity.push(*e),
                        }
                    }
                }
                // Summed over clients, from each client's top 20: an entity just outside every
                // client's top 20 is not counted.
                by_entity.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.net.cmp(&b.net)));
                by_entity.truncate(TOP_ENTITIES);
                json!({
                    "server": name,
                    "connection": one.map(|c| c.0),
                    "bytes_per_s": total,
                    "by_class": counts(&by_class),
                    "by_component": counts(&by_component),
                    "by_entity_top20": by_entity
                        .iter()
                        .map(|e| json!({ "net_entity": net_json(e.net), "bytes_per_s": e.bytes }))
                        .collect::<Vec<_>>(),
                })
            }
            "repl_explain_relevancy" => {
                let id = connection_arg(args)?;
                let net = net_arg(args)?;
                let (name, server) = self.server(args)?;
                if server.client_view(id).is_none() {
                    return Err(unknown_connection(id));
                }
                let e = server.explain_relevancy(id, net).ok_or_else(|| {
                    ToolError::not_found(
                        format!("net entity {}", net.to_bits()),
                        "repl_client_view lists a client's relevant entities",
                    )
                })?;
                let mut v = explanation_json(net, &e);
                v["server"] = json!(name);
                v["connection"] = json!(id.0);
                v
            }
            "repl_last_verdict" => {
                let id = connection_arg(args)?;
                let net = net_arg(args)?;
                let (name, server) = self.server(args)?;
                if server.client_view(id).is_none() {
                    return Err(unknown_connection(id));
                }
                let v = server.last_relevancy_verdict(id, net).ok_or_else(|| {
                    ToolError::not_found(
                        format!("a verdict on net entity {} for this client", net.to_bits()),
                        "repl_explain_relevancy lists the policies that judge an entity",
                    )
                })?;
                let (verdict, scale) = match v.verdict {
                    RelevancyVerdict::Keep => ("keep", None),
                    RelevancyVerdict::Drop => ("drop", None),
                    RelevancyVerdict::Scale(f) => ("scale", Some(f)),
                };
                json!({
                    "server": name,
                    "connection": id.0,
                    "net_entity": net_json(net),
                    "policy": v.policy,
                    "verdict": verdict,
                    "scale": scale,
                    "tick": v.tick,
                })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(ToolOutput::new(value))
    }
}
