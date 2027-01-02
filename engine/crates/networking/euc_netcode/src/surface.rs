//! `netcode_*`: a running client's clock, buffers and prediction, a server's input buffers and
//! resolved hits, the transport conditioner, and `.mnetcap` captures (NETC-08). It lives here
//! behind the `tools` feature, so a build without it has none of these tools; `euc_engine_mcp`
//! registers it.
//!
//! A host that runs netcode attaches each client, server and endpoint by name. The engine's MCP
//! server attaches none: its headless sessions run no networking, so every tool answers
//! `not_found` there.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::Entity;
use euc_transport::{ConnectionId, Endpoint, NetConditioner, PROFILES};
use serde_json::{json, Value};

use crate::{
    HitResolved, HitVerdict, InterpolationClock, NetVisualOffset, NetcodeClient, NetcodeServer,
    PressViews, VerdictCounts, HIT_LOG_TICKS,
};

/// The clients, servers and endpoints a host attached.
#[derive(Default)]
pub struct NetcodeSurface {
    clients: Vec<(String, NetcodeClient)>,
    servers: Vec<(String, NetcodeServer)>,
    endpoints: Vec<(String, Arc<Mutex<Endpoint>>)>,
    captures: Option<PathBuf>,
    written: u64,
    hitreg: Option<Box<dyn HitregRunner>>,
}

/// The longest hit-registration run a call may ask for, in server ticks, and the length when
/// it names none.
pub const HITREG_MAX_TICKS: u64 = 3_600;
pub const HITREG_DEFAULT_TICKS: u64 = 660;
/// Players a 128 Hz scenario may have before P7 (the spec's v2 limit).
pub const HITREG_128HZ_PLAYERS: u32 = 48;
/// Disagreement samples a report keeps.
pub const HITREG_SAMPLES: usize = 16;

/// One `netcode_hitreg_scenario` call, checked by the surface: a known transport profile, a
/// tick rate of 30, 60 or 128 inside the P7 gate, and a tick cap.
#[derive(Clone, Debug, PartialEq)]
pub struct HitregRequest {
    pub scenario: String,
    pub profile: String,
    pub tick_hz: u32,
    pub players: u32,
    /// The scripted run's server ticks, at most [`HITREG_MAX_TICKS`].
    pub max_ticks: u64,
    /// Wall-clock seconds the run may take; past them it stops and reports what it has.
    pub budget_s: f64,
}

/// What a hit-registration run found. It carries engine ids and numbers only: connection ids,
/// entity bits, shot numbers and verdicts, never an address, key or token.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HitregReport {
    /// Server ticks the script ran.
    pub ticks: u64,
    /// The run stopped at its tick cap or wall-clock budget before the script's end.
    pub truncated: bool,
    /// Every shooter's verdicts, summed, and each shooter's.
    pub verdicts: VerdictCounts,
    pub shooters: Vec<VerdictCounts>,
    /// The 99th percentile of the server's rewound view and trace per shot, in µs, measured on
    /// whatever cores the host has; `None` when no shot was rewound.
    pub p99_rewind_us: Option<f64>,
    /// Up to [`HITREG_SAMPLES`] verdicts that disagree with their claim.
    pub disagreements: Vec<HitResolved>,
}

/// Why a hit-registration run was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HitregError {
    /// An argument the runner does not take: its JSON pointer and why.
    Invalid {
        field: String,
        message: String,
    },
    /// A scenario the runner does not know; lists the ones it does.
    UnknownScenario {
        scenarios: Vec<String>,
    },
    /// Something the engine cannot run yet.
    Unsupported(String),
    Failed(String),
}

/// Runs hit-registration scenarios headless for `netcode_hitreg_scenario` (NETC-19). Netcode
/// owns the tool; the suite lives above it (`euc_gameplay_net`'s `HitregScenarios`), and a host
/// attaches one with [`NetcodeSurface::with_hitreg`]. A runner builds its own worlds and
/// loopback network for each run and never touches a host's sessions.
pub trait HitregRunner: Send {
    /// The scenarios it runs, by name.
    fn scenarios(&self) -> Vec<&'static str>;
    fn run(&mut self, request: &HitregRequest) -> Result<HitregReport, HitregError>;
}

impl NetcodeSurface {
    /// A surface with nothing attached.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_client(mut self, name: impl Into<String>, client: NetcodeClient) -> Self {
        self.clients.push((name.into(), client));
        self
    }

    pub fn with_server(mut self, name: impl Into<String>, server: NetcodeServer) -> Self {
        self.servers.push((name.into(), server));
        self
    }

    /// An endpoint whose conditioner `netcode_inject_latency` may set.
    pub fn with_endpoint(
        mut self,
        name: impl Into<String>,
        endpoint: Arc<Mutex<Endpoint>>,
    ) -> Self {
        self.endpoints.push((name.into(), endpoint));
        self
    }

    /// What runs `netcode_hitreg_scenario`.
    pub fn with_hitreg(mut self, runner: Box<dyn HitregRunner>) -> Self {
        self.hitreg = Some(runner);
        self
    }

    /// Where `netcode_capture` writes its files: the host's capture directory.
    pub fn with_capture_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.captures = Some(dir.into());
        self
    }
}

/// Picks `key`'s named entry, or the only one when the argument is left out.
fn pick<'a, T>(
    list: &'a [(String, T)],
    args: Args<'_>,
    key: &str,
    what: &str,
) -> Result<(&'a str, &'a T), ToolError> {
    let names = || {
        let names: Vec<&str> = list.iter().map(|(n, _)| n.as_str()).collect();
        format!("{what}s: {}", names.join(", "))
    };
    let found = match args.str(key) {
        Some(name) => list
            .iter()
            .find(|(n, _)| n == name)
            .ok_or_else(|| ToolError::not_found(format!("{what} `{name}`"), names()))?,
        None => match list {
            [one] => one,
            [] => {
                return Err(ToolError::not_found(
                    format!("a netcode {what}"),
                    format!("this host attached no netcode {what}"),
                ))
            }
            _ => {
                return Err(ToolError::invalid(
                    format!("/{key}"),
                    format!("more than one {what}: {}", names()),
                ))
            }
        },
    };
    Ok((found.0.as_str(), &found.1))
}

fn poisoned(what: &str) -> ToolError {
    ToolError::failed(format!("the {what}'s lock is poisoned"))
}

fn name_arg(what: &str) -> Value {
    json!({ "type": "string", "description": format!("The {what}'s name; optional when the host attached one.") })
}

fn verdict_name(v: &HitVerdict) -> String {
    match v {
        HitVerdict::Confirmed { zone, .. } => format!("confirmed (zone {zone})"),
        HitVerdict::Adjusted {
            zone, claimed_zone, ..
        } => format!("adjusted (zone {claimed_zone} to {zone})"),
        other => format!("{other:?}"),
    }
}

fn hit_json(h: &HitResolved) -> Value {
    json!({
        "shooter": h.shooter.0,
        "weapon": h.weapon.to_bits(),
        "shot_seq": h.shot_seq,
        "claim_target": h.claim.target.map(|t| t.to_bits()),
        "claim_slot": h.claim.slot,
        "claim_zone": h.claim.zone,
        "verdict": verdict_name(&h.verdict),
        "rewind_ms": h.rewind_ms,
        "trace": h.trace.map(|t| json!({
            "view_ticks": t.view.as_ticks_f64(),
            "origin": [t.origin.0.x, t.origin.0.y, t.origin.0.z],
            "end": [t.end.0.x, t.end.0.y, t.end.0.z],
            "shooter": t.shooter.to_bits(),
            "target": t.target.to_bits(),
        })),
    })
}

fn verdicts_json(v: &VerdictCounts) -> Value {
    json!({
        "confirmed": v.confirmed,
        "adjusted": v.adjusted,
        "misses": v.misses,
        "server_only": v.server_only,
        "no_hit": v.no_hit,
        "origin_mismatch": v.origin_mismatch,
        "too_old": v.too_old,
        "in_cover": v.in_cover,
        "fire_rate": v.fire_rate,
        "warmup": v.warmup,
        "unclaimed": v.unclaimed,
        "unmatched": v.unmatched,
        "projectile_hits": v.projectile_hits,
        "projectile_in_cover": v.projectile_in_cover,
        "agreement": v.agreement(),
    })
}

impl NetcodeSurface {
    fn clock(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let (name, client) = pick(&self.clients, args, "client", "client")?;
        let sync = client.clock_sync().ok_or_else(|| poisoned("client"))?;
        let interp = client
            .inspect(|_, world, _| {
                world.resource::<InterpolationClock>().map(|c| {
                    json!({
                        "delay_ms": c.delay_ms(),
                        "render_tick": c.render_tick(),
                    })
                })
            })
            .flatten();
        Ok(json!({
            "client": name,
            "synced": sync.is_synced(),
            "predicted_tick": sync.predicted_tick(),
            "server_tick_estimate": sync.server_tick_estimate(),
            "lead_ms": sync.lead_ms(),
            "lead_target_ms": sync.lead_target_ms(),
            "time_dilation": sync.time_dilation(),
            "wanted_scale": sync.wanted_scale(),
            "resyncs": sync.resyncs(),
            "holds": sync.holds(),
            "interpolation": interp,
        }))
    }

    fn buffers(&self, args: Args<'_>) -> Result<Value, ToolError> {
        if let Some(conn) = args.u64("connection") {
            let conn = u32::try_from(conn)
                .map(ConnectionId)
                .map_err(|_| ToolError::invalid("/connection", "not a connection id"))?;
            let (name, server) = pick(&self.servers, args, "server", "server")?;
            let b = server.buffer(conn).ok_or_else(|| {
                ToolError::not_found(
                    format!("connection {}", conn.0),
                    format!(
                        "server `{name}` has buffers for {:?}",
                        server.connections().iter().map(|c| c.0).collect::<Vec<_>>()
                    ),
                )
            })?;
            let s = &b.stats;
            return Ok(json!({
                "server": name,
                "connection": conn.0,
                "occupancy_ticks": b.occupancy_ticks,
                "target_ticks": b.target_ticks,
                "arrival_margin_ticks": b.arrival_margin,
                "srtt_ms": b.rtt_ms.0,
                "rttvar_ms": b.rtt_ms.1,
                "real": s.real,
                "synthesized": s.synthesized,
                "synthesized_streak": s.synthesized_streak,
                "longest_synthesized_streak": s.longest_synthesized_streak,
                "late": s.late,
                "dropped_out_of_window": s.dropped_out_of_window,
                "duplicates": s.duplicates,
                "malformed": s.malformed,
                "forged_flags": s.forged_flags,
                "flooded": s.flooded,
            }));
        }
        let (name, client) = pick(&self.clients, args, "client", "client")?;
        let (newest, acked, redundancy) =
            client.input_status().ok_or_else(|| poisoned("client"))?;
        let (interp, press) = client
            .inspect(|_, world, _| {
                (
                    world.resource::<InterpolationClock>().map(|c| {
                        let s = c.stats();
                        json!({
                            "frames": s.frames,
                            "starved_frames": s.starved_frames,
                            "samples": s.samples,
                            "extrapolated": s.extrapolated,
                            "held": s.held,
                        })
                    }),
                    world.resource::<PressViews>().map(|p| {
                        let s = p.stats();
                        json!({
                            "recorded": s.recorded,
                            "used": s.used,
                            "unstamped_presses": s.unstamped_presses,
                            "dropped": s.dropped,
                        })
                    }),
                )
            })
            .ok_or_else(|| poisoned("client"))?;
        Ok(json!({
            "client": name,
            "input_newest_tick": newest,
            "input_acked_through": acked,
            "input_unacked": match (newest, acked) {
                (Some(n), Some(a)) => n.saturating_sub(a),
                (Some(_), None) => 1,
                _ => 0,
            },
            "redundancy": redundancy,
            "interpolation": interp,
            "press_views": press,
        }))
    }

    fn prediction(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let (name, client) = pick(&self.clients, args, "client", "client")?;
        let counts = client.step_counts();
        let entity = match args.u64("entity") {
            Some(bits) => Some(
                Entity::from_bits(bits)
                    .ok_or_else(|| ToolError::invalid("/entity", "not an entity's bits"))?,
            ),
            None => None,
        };
        client
            .inspect(|predict, world, history| {
                let r = predict.last_report();
                let s = predict.stats();
                let offset = match entity {
                    Some(e) if world.is_alive(e) => Some(
                        world
                            .get::<NetVisualOffset>(e)
                            .map(|o| {
                                json!({
                                    "translation_m": o.translation.length(),
                                    "rotation_w": o.rotation.w,
                                })
                            }),
                    ),
                    Some(e) => {
                        return Err(ToolError::not_found(
                            format!("entity {}", e.to_bits()),
                            format!("client `{name}`'s world has no such entity"),
                        ))
                    }
                    None => None,
                };
                Ok(json!({
                    "client": name,
                    "newest_tick": predict.newest_tick(),
                    "history_ticks": predict.config().ring_ticks(),
                    "input_newest_tick": history.newest_tick(),
                    "steps": counts.steps,
                    "resyncs": counts.resyncs,
                    "holds": counts.holds,
                    "last_reconcile": {
                        "compared": r.compared,
                        "rollbacks": r.rollbacks,
                        "ticks_resimulated": r.ticks_resimulated,
                        "max_position_error_m": r.max_position_error_m,
                        "components_mismatched": r.components_mismatched,
                        "too_old": r.too_old,
                        "too_old_skipped": r.too_old_skipped,
                        "ahead": r.ahead,
                        "before_history": r.before_history,
                        "late_ownership": r.late_ownership,
                        "spawns_matched": r.spawns_matched.len(),
                    },
                    "totals": {
                        "predicted_ticks": s.predicted_ticks,
                        "compared": s.compared,
                        "rollbacks": s.rollbacks,
                        "ticks_resimulated": s.ticks_resimulated,
                        "too_old": s.too_old,
                        "ahead": s.ahead,
                        "snaps": s.snaps,
                        "too_old_skipped": s.too_old_skipped,
                        "skip_windows": s.skip_windows,
                        "skip_windows_recovered": s.skip_windows_recovered,
                        "before_history": s.before_history,
                        "spawns_confirmed": s.spawns_confirmed,
                        "spawns_adopted": s.spawns_adopted,
                        "spawns_expired": s.spawns_expired,
                    },
                    "entity": entity.map(|e| json!({ "id": e.to_bits(), "visual_offset": offset.flatten() })),
                }))
            })
            .ok_or_else(|| poisoned("client"))?
    }

    fn hit(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let tick = args
            .u64("match_tick")
            .ok_or_else(|| ToolError::invalid("/match_tick", "a server tick is required"))?;
        let (name, server) = pick(&self.servers, args, "server", "server")?;
        let (rows, dropped) = server.hits_at(tick).ok_or_else(|| {
            ToolError::not_found(
                format!("server tick {tick}"),
                format!("the log keeps the last {HIT_LOG_TICKS} ticks that ran"),
            )
        })?;
        let counts = server
            .inspect(|world| {
                world.resource::<crate::LagCompensator>().map(|lag| {
                    let mut per: Vec<Value> = Vec::new();
                    for c in server.connections() {
                        if let Some(s) = lag.connection_stats(c) {
                            per.push(json!({ "connection": c.0, "verdicts": verdicts_json(&s.verdicts) }));
                        }
                    }
                    json!({ "all": verdicts_json(&lag.stats().verdicts), "connections": per })
                })
            })
            .flatten();
        Ok(json!({
            "server": name,
            "match_tick": tick,
            "hits": rows.iter().map(hit_json).collect::<Vec<_>>(),
            "rows_dropped": dropped,
            "verdicts": counts,
        }))
    }

    fn inject_latency(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let profile = args
            .str("profile")
            .ok_or_else(|| ToolError::invalid("/profile", "a profile name is required"))?;
        let conditioner = NetConditioner::profile(profile).ok_or_else(|| {
            let names: Vec<&str> = PROFILES.iter().map(|(n, _)| *n).collect();
            ToolError::invalid("/profile", format!("profiles: {}", names.join(", ")))
        })?;
        let (name, endpoint) = pick(&self.endpoints, args, "endpoint", "endpoint")?;
        let applied = endpoint
            .lock()
            .map_err(|_| poisoned("endpoint"))?
            .set_conditioner(&conditioner);
        Ok(json!({ "endpoint": name, "profile": profile, "applied": applied }))
    }

    fn capture(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let seconds = args.f64("seconds");
        if let Some(s) = seconds
            && !(s > 0.0 && s <= f64::from(crate::MAX_CAPTURE_SECONDS))
        {
            return Err(ToolError::invalid("/seconds", "between 0 and 30 seconds"));
        }
        let (name, client) = pick(&self.clients, args, "client", "client")?;
        let dir = self.captures.clone().ok_or_else(|| {
            ToolError::not_found(
                "a capture directory",
                "this host attached no capture directory",
            )
        })?;
        let bytes = client
            .capture(seconds)
            .map_err(|e| ToolError::failed(e.to_string()))?;
        let file = crate::read_capture(&bytes).map_err(|e| ToolError::failed(e.to_string()))?;
        if file.records.is_empty() {
            return Err(ToolError::not_found(
                "a recorded tick",
                "the client has predicted no tick, or netcode.capture_seconds is 0",
            ));
        }
        self.written += 1;
        let id = format!(
            "{name}-{}-{}-{}",
            file.first_tick, file.last_tick, self.written
        );
        std::fs::create_dir_all(&dir).map_err(|e| ToolError::failed(e.to_string()))?;
        let path = dir.join(format!("{id}.mnetcap"));
        std::fs::write(&path, &bytes).map_err(|e| ToolError::failed(e.to_string()))?;
        let truncated = file
            .records
            .iter()
            .filter(|r| r.flags & crate::RECORD_TRUNCATED != 0)
            .count();
        let snaps = file
            .records
            .iter()
            .filter(|r| r.flags & crate::RECORD_SNAP != 0)
            .count();
        Ok(json!({
            "id": id,
            "path": path.display().to_string(),
            "bytes": bytes.len(),
            "ticks": file.records.len(),
            "first_tick": file.first_tick,
            "last_tick": file.last_tick,
            "truncated_ticks": truncated,
            "snap_ticks": snaps,
        }))
    }
}

impl NetcodeSurface {
    fn hitreg_scenario(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let field = |name: &str| format!("/{name}");
        let scenario = args
            .str("scenario")
            .ok_or_else(|| ToolError::invalid(field("scenario"), "a scenario name is required"))?;
        let profile = args.str("profile").unwrap_or("good_wifi");
        if NetConditioner::profile(profile).is_none() {
            let names: Vec<&str> = PROFILES.iter().map(|(n, _)| *n).collect();
            return Err(ToolError::invalid(
                field("profile"),
                format!("profiles: {}", names.join(", ")),
            ));
        }
        let tick_hz = args.u64("tick_hz").unwrap_or(60);
        let players = args.u64("players").unwrap_or(4);
        let p7 = args.str("phase") == Some("P7");
        // The spec's gate: a P6 run never reaches the 150-player 128 Hz bench.
        if tick_hz == 128 && players > u64::from(HITREG_128HZ_PLAYERS) && !p7 {
            return Err(ToolError::invalid(
                field("players"),
                format!(
                    "128 Hz is for modes of at most {HITREG_128HZ_PLAYERS} players before P7; set phase \"P7\" for more"
                ),
            ));
        }
        if ![30, 60, 128].contains(&tick_hz) {
            return Err(ToolError::invalid(field("tick_hz"), "30, 60 or 128"));
        }
        let max_ticks = args.u64("max_ticks").unwrap_or(HITREG_DEFAULT_TICKS);
        let budget_s = args.f64("budget_s").unwrap_or(120.0);
        let runner = self.hitreg.as_mut().ok_or_else(|| {
            ToolError::not_found(
                "a hit-registration runner",
                "this host attached no hit-registration scenarios",
            )
        })?;
        let request = HitregRequest {
            scenario: scenario.to_string(),
            profile: profile.to_string(),
            tick_hz: tick_hz as u32,
            players: players.min(u64::from(u32::MAX)) as u32,
            max_ticks: max_ticks.min(HITREG_MAX_TICKS),
            budget_s,
        };
        let report = runner.run(&request).map_err(|e| match e {
            HitregError::Invalid { field, message } => ToolError::invalid(field, message),
            HitregError::UnknownScenario { scenarios } => ToolError::not_found(
                format!("scenario `{scenario}`"),
                format!("scenarios: {}", scenarios.join(", ")),
            ),
            HitregError::Unsupported(why) => ToolError::failed(format!("not supported yet: {why}")),
            HitregError::Failed(why) => ToolError::failed(why),
        })?;
        Ok(json!({
            "scenario": request.scenario,
            "profile": request.profile,
            "tick_hz": request.tick_hz,
            "players": request.players,
            "ticks": report.ticks,
            "truncated": report.truncated,
            "agreement": report.verdicts.agreement(),
            "verdicts": verdicts_json(&report.verdicts),
            "shooters": report.shooters.iter().map(verdicts_json).collect::<Vec<_>>(),
            "p99_rewind_us": report.p99_rewind_us,
            "timing_note": "wall time on the host's shared cores; never fed to the simulation",
            "disagreements": report.disagreements.iter().map(hit_json).collect::<Vec<_>>(),
        }))
    }
}

impl AgentSurface for NetcodeSurface {
    fn namespace(&self) -> &'static str {
        "netcode"
    }

    fn summary(&self) -> &'static str {
        "Prediction and lag compensation: a client's clock sync, buffers and reconcile reports, a server's input buffers and resolved hits, the transport conditioner, and .mnetcap captures."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let only = |key: &str, what: &str| {
            json!({
                "type": "object",
                "properties": { key: name_arg(what) },
                "additionalProperties": false
            })
        };
        vec![
            ToolDesc::new(
                "netcode_clock",
                "Clock sync",
                "A client's clock: whether it is synced, the predicted tick, the server-tick estimate, the lead and its target in ms, the time dilation, resyncs and holds, and the interpolation delay and render tick.",
                Permission::WorldRead,
            )
            .input(only("client", "client"))
            .example("The only client", json!({})),
            ToolDesc::new(
                "netcode_buffers",
                "Netcode buffers",
                "With `connection`: a server's input buffer for it (occupancy and target in ticks, arrival margin, RTT, real, synthesised, late, dropped, duplicate, malformed and flooded counts). Without: a client's input history (newest and acked tick, unacked frames, redundancy), interpolation starvation counts and press-view counts.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "client": name_arg("client"),
                    "server": name_arg("server"),
                    "connection": { "type": "integer", "minimum": 0, "maximum": u32::MAX }
                },
                "additionalProperties": false
            }))
            .example("A client's buffers", json!({ "client": "client" }))
            .example("A server's buffer for one connection", json!({ "server": "server", "connection": 16384 })),
            ToolDesc::new(
                "netcode_prediction",
                "Prediction",
                "A client's prediction: the newest predicted tick, the history depth, step counts, the last ReconcileReport (compared, rollbacks, ticks re-simulated, largest correction, mismatched components) and totals; with `entity`, its visual offset.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "client": name_arg("client"),
                    "entity": { "type": "integer", "minimum": 0, "description": "An entity's bits in the client's world." }
                },
                "additionalProperties": false
            }))
            .example("The only client", json!({})),
            ToolDesc::new(
                "netcode_hit",
                "Resolved hits",
                "A server's HitResolved rows for one server tick (shooter, weapon, shot, claim, verdict, rewind), kept for the last 120 ticks, and the verdict counts overall and per connection.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "server": name_arg("server"),
                    "match_tick": { "type": "integer", "minimum": 0 }
                },
                "required": ["match_tick"],
                "additionalProperties": false
            }))
            .example("One tick", json!({ "match_tick": 600 })),
            ToolDesc::new(
                "netcode_inject_latency",
                "Inject latency",
                "Sets an attached endpoint's network conditioner to a named profile (lan, good_wifi, cross_continent, mobile_hotspot, terrible). Dev and test builds only.",
                Permission::NetSimulate,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "endpoint": name_arg("endpoint"),
                    "profile": { "type": "string" }
                },
                "required": ["profile"],
                "additionalProperties": false
            }))
            .example("A long round trip", json!({ "profile": "cross_continent" })),
            ToolDesc::new(
                "netcode_capture",
                "Net capture",
                "Writes the last `seconds` (default all, at most 30) of a client's capture ring as an .mnetcap file in the host's capture directory: per tick the clock sample, the input frame, the reconcile counts and the predicted and server states as replication encodes them. It holds no token, key, address or user id, and goes nowhere else.",
                Permission::Capture,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "client": name_arg("client"),
                    "seconds": { "type": "number", "exclusiveMinimum": 0, "maximum": 30 }
                },
                "additionalProperties": false
            }))
            .example("The last two seconds", json!({ "seconds": 2 })),
            ToolDesc::new(
                "netcode_hitreg_scenario",
                "Hit-registration scenario",
                "Runs a hit-registration scenario headless: a server and its clients in worlds of their own on a loopback network the runner builds (never a session the host has open), pairs of shooters firing at strafing targets through the transport profile's link. Answers the claim agreement, the verdict counts summed and per shooter, the p99 cost of the server's rewound trace in µs (wall time on shared cores), up to 16 disagreement samples (connection ids, entity bits, shot numbers and verdicts only), and whether the run was cut short by `max_ticks` or `budget_s`. 128 Hz with more than 48 players is refused unless `phase` is \"P7\".",
                Permission::NetSimulate,
            )
            .output(serde_json::json!({"type": "object", "properties": {"agreement": {"type": "number"}, "disagreements": {"type": "array"}, "p99_rewind_us": {"type": "number"}, "players": {"type": "integer"}, "profile": {"type": "string"}, "scenario": {"type": "string"}, "shooters": {"type": "array", "items": {"type": "object", "properties": {"adjusted": {"type": "integer"}, "agreement": {"type": "number"}, "confirmed": {"type": "integer"}, "fire_rate": {"type": "integer"}, "in_cover": {"type": "integer"}, "misses": {"type": "integer"}, "no_hit": {"type": "integer"}, "origin_mismatch": {"type": "integer"}, "projectile_hits": {"type": "integer"}, "projectile_in_cover": {"type": "integer"}, "server_only": {"type": "integer"}, "too_old": {"type": "integer"}, "unclaimed": {"type": "integer"}, "unmatched": {"type": "integer"}, "warmup": {"type": "integer"}}}}, "tick_hz": {"type": "integer"}, "ticks": {"type": "integer"}, "timing_note": {"type": "string"}, "truncated": {"type": "boolean"}, "verdicts": {"type": "object", "properties": {"adjusted": {"type": "integer"}, "agreement": {"type": "number"}, "confirmed": {"type": "integer"}, "fire_rate": {"type": "integer"}, "in_cover": {"type": "integer"}, "misses": {"type": "integer"}, "no_hit": {"type": "integer"}, "origin_mismatch": {"type": "integer"}, "projectile_hits": {"type": "integer"}, "projectile_in_cover": {"type": "integer"}, "server_only": {"type": "integer"}, "too_old": {"type": "integer"}, "unclaimed": {"type": "integer"}, "unmatched": {"type": "integer"}, "warmup": {"type": "integer"}}}}, "required": ["agreement", "disagreements", "p99_rewind_us", "players", "profile", "scenario", "shooters", "tick_hz", "ticks", "timing_note", "truncated", "verdicts"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "scenario": { "type": "string", "description": "strafe_chest, strafe_head or press_between_frames." },
                    "profile": { "type": "string", "description": "A transport conditioner profile; default good_wifi." },
                    "tick_hz": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "30, 60 (default) or 128." },
                    "players": { "type": "integer", "minimum": 2, "maximum": 1000, "description": "Even: shooter and target pairs. Default 4." },
                    "phase": { "type": "string", "enum": ["P3", "P4", "P5", "P6", "P7"] },
                    "max_ticks": { "type": "integer", "minimum": 60, "maximum": HITREG_MAX_TICKS, "description": "Server ticks of script; default 660." },
                    "budget_s": { "type": "number", "exclusiveMinimum": 0, "maximum": 600, "description": "Wall-clock seconds before the run stops and reports what it has; default 120." }
                },
                "required": ["scenario"],
                "additionalProperties": false
            }))
            .example("Two pairs on a clean link", json!({ "scenario": "strafe_chest", "profile": "lan", "players": 4 })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "netcode_clock" => self.clock(args)?,
            "netcode_buffers" => self.buffers(args)?,
            "netcode_prediction" => self.prediction(args)?,
            "netcode_hit" => self.hit(args)?,
            "netcode_inject_latency" => self.inject_latency(args)?,
            "netcode_capture" => self.capture(args)?,
            "netcode_hitreg_scenario" => self.hitreg_scenario(args)?,
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(ToolOutput::new(value))
    }
}
