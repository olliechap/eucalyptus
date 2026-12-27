//! `world_*`: world partition inside a headless session, as an agent surface (WPART-21), built
//! with the `tools` feature. `euc_engine_mcp` registers it.
//!
//! A session has no streamed world until one is put in it: `world_setup` generates one (a
//! square of leaf cells around the origin with a few entities each, read from a scripted disk
//! with a latency, or with `disk: "io"` from a real IO service), or a host installs its own
//! with [`install_partition`], or with [`install_partition_with_io`] through an IO service.
//! A session that streams through an IO service has it attached, so the `io_*` tools read it
//! with `session` (IO-13). Either way a
//! `world.stream` system in the world's schedule runs the partition once a tick, so the
//! session's own stepping streams it. The other tools then read the partition and steer it:
//! place and drive streaming sources, pin regions, switch data layers, open, close and seal the
//! portals of interiors (WPART-41), and read the cells, the stats, the timeline and the pop-ins.
//!
//! The surface lives in the cook crate because generating a world needs the cook's writers,
//! and `euc_world` cannot depend on them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut, MAX_STEP};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, Resource, World};
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellIo, CellState, DataLayerId, DataLayerKind, DebugCell,
    DebugLookahead, GridDesc, InteriorId, LayerState, ManifestLayer, MotionModel, PartitionRole,
    PartitionSettings, PayloadRecord, PortalId, PortalKind, PortalRecord, RegionPin, ScriptedIo,
    SourcePriority, StreamingSource, StreamingStats, WorldManifest, WorldPartition, CELL_STATES,
    ENTITIES_KIND,
};
use serde_json::{json, Map, Value};

use crate::{
    build_interior_static_meshes, EntityPayloadBuilder, InteriorDesc, InteriorStaticMesh,
    ManifestBuilder, PortalDesc, StaticMeshObject,
};

/// The invariants of this namespace (module spec, "Invariants to put in every prompt").
pub const WORLD_INVARIANTS: [&str; 7] = [
    "No IO or decode work blocks the main thread; all waiting is through readiness polls.",
    "A cell never unloads while it is visible and its HLOD representative is not resident.",
    "Structural ECS changes from streaming happen only inside the partition's update, sliced \
     to the activation budget.",
    "Authoritative positions are WorldPos (f64); f32 local positions never leave the client \
     process and never enter save files or the network.",
    "OriginShift is applied by every consumer in the same tick it is published.",
    "Cook output is deterministic: the same inputs give a bit-identical manifest.",
    "euc_world never names a payload type from another crate; it only sees CellPayloadKind.",
];

/// The component on every entity of a generated world: which entity of its cell it is.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct GeneratedProp {
    pub serial: i32,
}

impl Component for GeneratedProp {}

/// The data layer a generated world has when asked for one.
pub const GENERATED_LAYER: DataLayerId = DataLayerId(1);

/// The asset id a generated world's rooms are sub-assets of.
const GENERATED_WORLD: AssetId = AssetId(0x6765_6e65_7261_7465_645f_776f_726c_6400);

const MAX_PATH_POINTS: usize = 256;
const MAX_ROOMS: u64 = 64;
const MAX_LIST: u64 = 1_000;

enum SessionIo {
    Scripted(Box<ScriptedIo>),
    Host(Box<dyn CellIo + Send>),
}

/// A source the session moves along a path, a step every tick.
struct Drive {
    entity: Entity,
    path: Vec<WorldPos>,
    next: usize,
    speed_mps: f64,
}

struct Inner {
    partition: WorldPartition,
    io: SessionIo,
    /// The partition's tick: one more for every run of `world.stream`.
    tick: u64,
    /// The nominal tick length, refreshed by every `world_*` call from the session's rate.
    dt: f64,
    /// The sources the tools made, by name.
    sources: BTreeMap<String, Entity>,
    drives: Vec<Drive>,
}

/// A session's partition, as a resource of its world. The `world.stream` system and the tools
/// share it.
#[derive(Clone)]
pub struct SessionPartition(Arc<Mutex<Inner>>);

impl Resource for SessionPartition {}

impl SessionPartition {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Runs `f` on the partition, for a host that installed its own and wants to add payload
    /// kinds or read it.
    pub fn with<R>(&self, f: impl FnOnce(&mut WorldPartition) -> R) -> R {
        f(&mut self.lock().partition)
    }
}

/// Puts a host's own partition in a session's world, with the IO it reads through, and adds
/// the `world.stream` system that runs it once a tick. The `world_*` tools then work on it as
/// they do on a generated one. False, and nothing changes, when the world already has one.
pub fn install_partition(
    world: &mut World,
    partition: WorldPartition,
    io: Box<dyn CellIo + Send>,
    tick_hz: u32,
) -> bool {
    install(world, partition, SessionIo::Host(io), tick_hz)
}

/// [`install_partition`] reading through an IO service: the partition streams through an
/// [`euc_world::IoBridge`] over `io`, and `io` becomes the session's service, which the `io_*`
/// tools read with `session` (IO-13). False, and nothing changes, when the session's world
/// already has a partition or the session has no world.
pub fn install_partition_with_io(
    session: &mut dyn SessionMut,
    partition: WorldPartition,
    io: Arc<euc_io::Io>,
) -> bool {
    let rate = session.tick_rate().max(1);
    let Some(world) = session.get_mut::<World>() else {
        return false;
    };
    let bridge = euc_world::IoBridge::new(Arc::clone(&io));
    if !install(world, partition, SessionIo::Host(Box::new(bridge)), rate) {
        return false;
    }
    euc_io::attach_session_io(session, io);
    true
}

fn install(world: &mut World, partition: WorldPartition, io: SessionIo, tick_hz: u32) -> bool {
    if world.resource::<SessionPartition>().is_some() {
        return false;
    }
    world.insert_resource(SessionPartition(Arc::new(Mutex::new(Inner {
        partition,
        io,
        tick: 0,
        dt: 1.0 / f64::from(tick_hz.max(1)),
        sources: BTreeMap::new(),
        drives: Vec::new(),
    }))));
    world.add_system("world.stream", stream_tick);
    true
}

/// One tick: the driven sources take a step, then the partition streams around every source.
fn stream_tick(world: &mut World) {
    let Some(shared) = world.resource::<SessionPartition>().cloned() else {
        return;
    };
    let mut guard = shared.lock();
    let inner = &mut *guard;
    inner.tick += 1;
    let dt = inner.dt;
    inner
        .drives
        .retain_mut(|drive| step_drive(drive, world, dt));
    match &mut inner.io {
        SessionIo::Scripted(io) => {
            io.set_tick(inner.tick);
            inner.partition.update(inner.tick, world, io.as_mut());
        }
        SessionIo::Host(io) => {
            inner.partition.update(inner.tick, world, io.as_mut());
        }
    }
}

/// Moves a driven source one tick along its path. False when it has arrived or is gone.
fn step_drive(drive: &mut Drive, world: &mut World, dt: f64) -> bool {
    let Some(source) = world.get_mut::<StreamingSource>(drive.entity) else {
        return false;
    };
    let start = source.position.0;
    let mut pos = start;
    let mut left = drive.speed_mps * dt;
    while left > 0.0 && drive.next < drive.path.len() {
        let to = drive.path[drive.next].0;
        let (dx, dy, dz) = (to.x - pos.x, to.y - pos.y, to.z - pos.z);
        let distance = (dx * dx + dy * dy + dz * dz).sqrt();
        if distance <= left {
            pos = to;
            drive.next += 1;
            left -= distance;
        } else {
            let k = left / distance;
            pos = DVec3::new(pos.x + dx * k, pos.y + dy * k, pos.z + dz * k);
            left = 0.0;
        }
    }
    let arrived = drive.next >= drive.path.len();
    source.position = WorldPos(pos);
    source.velocity_m_s = if arrived {
        Vec3::new(0.0, 0.0, 0.0)
    } else {
        Vec3::new(
            ((pos.x - start.x) / dt) as f32,
            ((pos.y - start.y) / dt) as f32,
            ((pos.z - start.z) / dt) as f32,
        )
    };
    !arrived
}

/// World partition tools over a host's headless sessions.
pub struct WorldSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl WorldSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

fn world_of(session: &mut dyn SessionMut) -> Result<&mut World, ToolError> {
    session.require_mut::<World>("the world", "The host gives every session a world.")
}

/// The session's partition, its tick length refreshed from the session's rate.
fn partition_of(session: &mut dyn SessionMut) -> Result<SessionPartition, ToolError> {
    let id = session.id().to_string();
    let dt = 1.0 / f64::from(session.tick_rate().max(1));
    let world = world_of(session)?;
    let shared = world
        .resource::<SessionPartition>()
        .cloned()
        .ok_or_else(|| {
            ToolError::not_found(
                format!("a streamed world in session `{id}`"),
                "Call world_setup on the session first.",
            )
        })?;
    shared.lock().dt = dt;
    Ok(shared)
}

fn pos_json(pos: WorldPos) -> Value {
    json!([pos.0.x, pos.0.y, pos.0.z])
}

fn bounds_json(bounds: DAabb) -> Value {
    json!({ "min": pos_json(bounds.min), "max": pos_json(bounds.max) })
}

/// A cell as text: `level/x/y/slab`.
fn cell_text(cell: CellId) -> String {
    format!("{}/{}/{}/{}", cell.level(), cell.x(), cell.y(), cell.slab())
}

fn parse_cell(text: &str, pointer: &str) -> Result<CellId, ToolError> {
    let bad = || ToolError::invalid(pointer, "expected a cell as `level/x/y/slab`");
    let parts: Vec<&str> = text.split('/').collect();
    if parts.len() != 4 {
        return Err(bad());
    }
    let level = parts[0].parse::<u8>().map_err(|_| bad())?;
    let x = parts[1].parse::<u32>().map_err(|_| bad())?;
    let y = parts[2].parse::<u32>().map_err(|_| bad())?;
    let slab = parts[3].parse::<u8>().map_err(|_| bad())?;
    CellId::new(level, x, y, slab).ok_or_else(bad)
}

fn parse_pos(value: Option<&Value>, pointer: &str) -> Result<WorldPos, ToolError> {
    let Some(Value::Array(parts)) = value else {
        return Err(ToolError::invalid(pointer, "expected [x, y, z] in metres"));
    };
    let numbers: Vec<f64> = parts.iter().filter_map(Value::as_f64).collect();
    if numbers.len() != 3 || parts.len() != 3 || numbers.iter().any(|n| !n.is_finite()) {
        return Err(ToolError::invalid(pointer, "expected three finite numbers"));
    }
    Ok(WorldPos(DVec3::new(numbers[0], numbers[1], numbers[2])))
}

fn parse_bounds(value: Option<&Value>, pointer: &str) -> Result<DAabb, ToolError> {
    let Some(Value::Object(object)) = value else {
        return Err(ToolError::invalid(
            pointer,
            "expected { min: [x, y, z], max: [x, y, z] }",
        ));
    };
    let min = parse_pos(object.get("min"), &format!("{pointer}/min"))?;
    let max = parse_pos(object.get("max"), &format!("{pointer}/max"))?;
    if min.0.x > max.0.x || min.0.y > max.0.y || min.0.z > max.0.z {
        return Err(ToolError::invalid(
            pointer,
            "min must not be past max on any axis",
        ));
    }
    Ok(DAabb { min, max })
}

fn parse_state(name: &str, pointer: &str) -> Result<CellState, ToolError> {
    CELL_STATES
        .into_iter()
        .find(|state| format!("{state:?}").eq_ignore_ascii_case(name))
        .ok_or_else(|| ToolError::invalid(pointer, format!("expected one of {}", state_names())))
}

fn state_names() -> String {
    CELL_STATES
        .iter()
        .map(|state| format!("{state:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn number_in(
    args: Args<'_>,
    key: &str,
    range: std::ops::RangeInclusive<f64>,
) -> Result<Option<f64>, ToolError> {
    match args.get(key) {
        None => Ok(None),
        Some(value) => match value.as_f64() {
            Some(n) if range.contains(&n) => Ok(Some(n)),
            _ => Err(ToolError::invalid(
                format!("/{key}"),
                format!("expected {} to {}", range.start(), range.end()),
            )),
        },
    }
}

fn integer_in(
    args: Args<'_>,
    key: &str,
    default: u64,
    range: std::ops::RangeInclusive<u64>,
) -> Result<u64, ToolError> {
    match args.get(key) {
        None => Ok(default),
        Some(value) => match value.as_u64() {
            Some(n) if range.contains(&n) => Ok(n),
            _ => Err(ToolError::invalid(
                format!("/{key}"),
                format!("expected {} to {}", range.start(), range.end()),
            )),
        },
    }
}

fn stats_json(stats: &StreamingStats) -> Value {
    let mut cells = Map::new();
    for state in CELL_STATES {
        cells.insert(format!("{state:?}"), json!(stats.cells_in(state)));
    }
    json!({
        "tick": stats.tick,
        "cells": cells,
        "wanted": stats.wanted,
        "resident": stats.resident,
        "in_flight_bytes": stats.in_flight_bytes,
        "held": stats.held,
        "proxies_resident": stats.proxies_resident,
        "proxies_shown": stats.proxies_shown,
        "proxy_resident_bytes": stats.proxy_resident_bytes,
        "proxy_in_flight_bytes": stats.proxy_in_flight_bytes,
        "live_entities": stats.live_entities,
        "cell_arenas": {
            "cells": stats.cell_arenas,
            "used_bytes": stats.cell_arena_used_bytes,
            "committed_bytes": stats.cell_arena_committed_bytes,
        },
        "pressure": {
            "level": format!("{:?}", stats.pressure),
            "cells_shed": stats.cells_shed_on_pressure,
            "prefetch_held": stats.prefetch_held_on_pressure,
            "holds_dropped": stats.holds_dropped_on_pressure,
        },
        "pop_ins_now": stats.pop_ins_now,
        "holes_now": stats.holes_now,
        "deadline_hit_ratio": stats.deadline_hit_ratio(),
        "totals": totals_json(stats, &StreamingStats::default()),
    })
}

/// The counters of `stats` since `since`.
fn totals_json(stats: &StreamingStats, since: &StreamingStats) -> Value {
    json!({
        "pop_in_events": stats.pop_in_events - since.pop_in_events,
        "pop_in_cell_ticks": stats.pop_in_cell_ticks - since.pop_in_cell_ticks,
        "hole_cell_ticks": stats.hole_cell_ticks - since.hole_cell_ticks,
        "deadlines_met": stats.deadlines_met - since.deadlines_met,
        "deadlines_missed": stats.deadlines_missed - since.deadlines_missed,
        "requests": stats.requests - since.requests,
        "read_failures": stats.read_failures - since.read_failures,
        "timeouts": stats.timeouts - since.timeouts,
        "cells_failed": stats.cells_failed - since.cells_failed,
        "cells_activated": stats.cells_activated - since.cells_activated,
        "cells_deactivated": stats.cells_deactivated - since.cells_deactivated,
        "entities_spawned": stats.entities_spawned - since.entities_spawned,
        "entities_despawned": stats.entities_despawned - since.entities_despawned,
        "origin_shifts": stats.origin_shifts - since.origin_shifts,
    })
}

fn layers_json(partition: &WorldPartition) -> Value {
    partition
        .layers()
        .iter()
        .map(|(layer, state)| {
            json!({
                "id": layer.id.0,
                "name": layer.name,
                "kind": format!("{:?}", layer.kind),
                "state": format!("{state:?}"),
            })
        })
        .collect()
}

fn asset_of(cell: CellId, layer: bool) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | if layer { 3 } else { 1 })
}

/// A generated world's payloads: each asset's bytes, at level 0.
type Payloads = Vec<(AssetId, Vec<u8>)>;

/// A generated world: `side` by `side` leaf cells around the origin, `per_cell` entities in
/// each, and `per_layer` more in each cell's [`GENERATED_LAYER`] payload when not 0. The
/// `rooms` cells nearest the origin have a room each ([`add_rooms`]).
fn generate(
    side: u32,
    per_cell: u32,
    per_layer: u32,
    rooms: u32,
) -> Result<(WorldManifest, Payloads), ToolError> {
    let grid = GridDesc::default();
    let kind = payload_kind_hash(ENTITIES_KIND);
    let mut builder = ManifestBuilder::new(grid);
    let mut payloads = Payloads::new();
    if per_layer > 0 {
        builder.add_layer(ManifestLayer {
            id: GENERATED_LAYER,
            kind: DataLayerKind::Custom,
            priority: 0,
            replicated: false,
        });
    }
    let failed = |what: &str, err: &dyn std::fmt::Display| {
        ToolError::failed(format!("the generated world's {what} did not build: {err}"))
    };
    let first = grid.cells_per_side(0) / 2 - side / 2;
    for y in first..first + side {
        for x in first..first + side {
            let Some(cell) = CellId::new(0, x, y, 0) else {
                continue;
            };
            let base = (u64::from(y) << 40) | (u64::from(x) << 20);
            for (layer, count, offset) in [(false, per_cell, 1), (true, per_layer, 0x1_0000)] {
                if layer && count == 0 {
                    continue;
                }
                let mut payload = EntityPayloadBuilder::new();
                for i in 0..count {
                    payload.add_value(
                        base | (u64::from(i) + offset),
                        GeneratedProp::type_info().path,
                        &GeneratedProp { serial: i as i32 }.to_value(),
                    );
                }
                let bytes = payload
                    .finish()
                    .map_err(|err| failed("cell payload", &err))?;
                let asset = asset_of(cell, layer);
                builder.add_payload(
                    cell,
                    PayloadRecord {
                        kind,
                        layer: layer.then_some(GENERATED_LAYER),
                        asset,
                        level: 0,
                        stored_bytes: bytes.len() as u32,
                        raw_bytes: bytes.len() as u32,
                    },
                );
                payloads.push((asset, bytes));
            }
            builder.include_height(cell, 0.0, 8.0);
        }
    }
    add_rooms(&grid, side, rooms, &mut builder, &mut payloads)
        .map_err(|err| failed("rooms", &err))?;
    let bytes = builder.finish().map_err(|err| failed("manifest", &err))?;
    let manifest = WorldManifest::open(bytes).map_err(|err| failed("manifest", &err))?;
    Ok((manifest, payloads))
}

/// Adds `rooms` interiors (WPART-41), numbered from 1, to a generated world: each 8 by 6 m in
/// the middle of a leaf cell of its own, nearest the origin first, with a closed door of the
/// same number to the exterior in its low z wall and one static mesh.
fn add_rooms(
    grid: &GridDesc,
    side: u32,
    rooms: u32,
    builder: &mut ManifestBuilder,
    payloads: &mut Payloads,
) -> Result<(), crate::StaticMeshError> {
    if rooms == 0 {
        return Ok(());
    }
    let half = i64::from(side / 2);
    let mut spots: Vec<(i64, i64)> = (-half..half)
        .flat_map(|z| (-half..half).map(move |x| (x, z)))
        .collect();
    // Twice the distance from the origin to the cell's centre, squared.
    let from_origin = |v: i64| (2 * v + 1) * (2 * v + 1);
    spots.sort_by_key(|&(x, z)| (from_origin(x) + from_origin(z), z, x));
    let at = |x: f64, y: f64, z: f64| WorldPos(DVec3::new(x, y, z));
    let mut interiors = Vec::new();
    let mut objects = Vec::new();
    for (id, (x, z)) in (1..=rooms).zip(spots) {
        let cx = (x as f64 + 0.5) * grid.leaf_size_m;
        let cz = (z as f64 + 0.5) * grid.leaf_size_m;
        let desc = InteriorDesc {
            id: InteriorId(id),
            bounds: DAabb {
                min: at(cx - 4.0, 0.0, cz - 3.0),
                max: at(cx + 4.0, 3.0, cz + 3.0),
            },
        };
        builder.add_interior(desc);
        builder.add_portal(PortalDesc {
            id: PortalId(id),
            from: desc.id,
            to: None,
            kind: PortalKind::Door,
            flags: 0,
            door: None,
            centre: at(cx, 1.1, cz - 3.0),
            normal: [0.0, 0.0, -1.0],
            half_extents: [0.5, 1.1],
        });
        objects.push(InteriorStaticMesh {
            interior: desc.id,
            mesh: StaticMeshObject {
                guid: u64::from(id),
                cell: grid.assign(desc.bounds).cell,
                layer: None,
                mesh: AssetId::derive(GENERATED_WORLD, "mesh"),
                material: AssetId::NONE,
                position: at(cx, 0.0, cz),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
                flags: 0,
            },
        });
        interiors.push(desc);
    }
    let build = build_interior_static_meshes(grid, GENERATED_WORLD, &interiors, &objects)?;
    build.add_to_manifest(builder);
    payloads.extend(build.payloads.into_iter().map(|p| (p.asset, p.bytes)));
    Ok(())
}

/// The disk a generated world reads from: the scripted one, which answers after a set number
/// of ticks, or a real IO service over memory (`disk: "io"`), which reads on its own threads.
fn disk(
    args: Args<'_>,
    payloads: Payloads,
) -> Result<(SessionIo, Option<Arc<euc_io::Io>>), ToolError> {
    match args.str("disk").unwrap_or("scripted") {
        "scripted" => {
            let latency = integer_in(args, "read_latency_ticks", 2, 0..=600)? as u32;
            let jitter = integer_in(args, "read_jitter_ticks", 0, 0..=600)? as u32;
            let mut io = ScriptedIo::new(args.u64("seed").unwrap_or(0));
            for (asset, bytes) in payloads {
                io.insert(asset, 0, bytes);
            }
            io.set_latency(latency, jitter);
            Ok((SessionIo::Scripted(Box::new(io)), None))
        }
        "io" => {
            let mount = euc_io::MemoryMount::new("world_setup");
            for (asset, bytes) in payloads {
                mount.insert_asset(asset, 0, bytes);
            }
            let vfs = euc_io::Vfs::new();
            vfs.mount(Box::new(mount), 0);
            let settings = euc_io::IoSettings::default();
            let service = Arc::new(euc_io::Io::new(
                Arc::new(vfs),
                Arc::new(euc_io::ResidencyManager::new(settings.budgets())),
                settings.io_config(),
            ));
            let bridge = euc_world::IoBridge::new(Arc::clone(&service));
            Ok((SessionIo::Host(Box::new(bridge)), Some(service)))
        }
        _ => Err(ToolError::invalid("/disk", "expected scripted or io")),
    }
}

fn setup(session: &mut dyn SessionMut, args: Args<'_>) -> Result<Value, ToolError> {
    let id = session.id().to_string();
    let rate = session.tick_rate().max(1);
    let world = world_of(session)?;
    if world.resource::<SessionPartition>().is_some() {
        return Err(ToolError::failed(format!(
            "session `{id}` already has a streamed world; open a new session for another"
        )));
    }
    let side = integer_in(args, "cells_per_side", 16, 2..=64)? as u32;
    if !side.is_multiple_of(2) {
        return Err(ToolError::invalid(
            "/cells_per_side",
            "expected an even number",
        ));
    }
    let per_cell = integer_in(args, "entities_per_cell", 4, 0..=64)? as u32;
    let per_layer = integer_in(args, "layer_entities_per_cell", 0, 0..=16)? as u32;
    let rooms = integer_in(args, "rooms", 0, 0..=MAX_ROOMS)? as u32;
    if rooms > side * side {
        return Err(ToolError::invalid(
            "/rooms",
            format!("expected at most one a cell: {}", side * side),
        ));
    }
    let role = match args.str("role").unwrap_or("client") {
        "client" => PartitionRole::Client,
        "server" => PartitionRole::Server,
        _ => return Err(ToolError::invalid("/role", "expected client or server")),
    };
    let mut settings = PartitionSettings::defaults(role);
    settings.planner.tick_hz = rate;
    if let Some(radius) = number_in(args, "load_radius_m", 1.0..=20_000.0)? {
        settings.planner.load_radius_m[0] = radius as f32;
    }
    if let Some(seconds) = number_in(args, "lookahead_s", 0.0..=16.0)? {
        settings.planner.lookahead_s = seconds as f32;
        settings.planner.air_lookahead_s = (seconds * 2.0) as f32;
    }
    if let Some(cells) = args.get("max_resident_cells") {
        settings.planner.max_resident_cells = match cells.as_u64() {
            Some(n) if (1..=100_000).contains(&n) => n as u32,
            _ => {
                return Err(ToolError::invalid(
                    "/max_resident_cells",
                    "expected 1 to 100000",
                ))
            }
        };
    }
    let (manifest, payloads) = generate(side, per_cell, per_layer, rooms)?;
    let (io, service) = disk(args, payloads)?;
    let partition = WorldPartition::with_settings(manifest, &settings)
        .map_err(|err| ToolError::failed(format!("the partition did not open: {err}")))?;
    world.register_reflect::<GeneratedProp>();
    let grid = *partition.manifest().grid();
    let half = f64::from(side / 2) * grid.leaf_size_m;
    let mut out = json!({
        "session": id,
        "cells": partition.manifest().cell_count(),
        "entities": u64::from(side) * u64::from(side) * u64::from(per_cell),
        "bounds": { "min": [-half, 0.0, -half], "max": [half, 8.0, half] },
        "leaf_size_m": grid.leaf_size_m,
        "role": if role == PartitionRole::Server { "server" } else { "client" },
        "load_radius_m": settings.planner.load_radius_m[0],
        "lookahead_s": settings.planner.lookahead_s,
        "max_resident_cells": settings.planner.max_resident_cells,
        "layers": layers_json(&partition),
        "disk": if service.is_some() { "io" } else { "scripted" },
    });
    if rooms > 0 {
        out["rooms"] = json!(rooms);
    }
    install(world, partition, io, rate);
    if let Some(service) = service {
        // The io_* tools read the service this session streams through.
        euc_io::attach_session_io(session, service);
    }
    Ok(out)
}

fn grid(inner: &Inner) -> Value {
    let partition = &inner.partition;
    let grid = partition.manifest().grid();
    let pins: Vec<Value> = partition
        .planner()
        .pins()
        .map(|(pin, bounds)| json!({ "pin": pin.0, "bounds": bounds_json(bounds) }))
        .collect();
    json!({
        "leaf_size_m": grid.leaf_size_m,
        "levels": grid.levels,
        "world_half_extent_m": grid.world_half_extent_m,
        "slab_height_m": grid.slab_height_m,
        "cells": partition.manifest().cell_count(),
        "tick": inner.tick,
        "local_origin": pos_json(partition.local_origin()),
        "layers": layers_json(partition),
        "pins": pins,
    })
}

fn cell_at(inner: &Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let partition = &inner.partition;
    let grid = partition.manifest().grid();
    let pos = parse_pos(args.get("pos"), "/pos")?;
    let level = integer_in(args, "level", 0, 0..=u64::from(grid.levels - 1))? as u8;
    let cell = CellId::from_world(pos, level, grid);
    let record = partition.manifest().find(cell);
    Ok(json!({
        "cell": cell_text(cell),
        "bounds": bounds_json(cell.bounds(grid)),
        "in_manifest": record.is_some(),
        "bytes": record.map_or(0, |record| record.bytes),
        "state": format!("{:?}", partition.cell_state(cell)),
    }))
}

fn debug_cell_json(cell: &DebugCell, partition: &WorldPartition) -> Value {
    let bytes = partition
        .manifest()
        .find(cell.cell)
        .map_or(0, |record| record.bytes);
    // What the cell's arena holds, for a cell that has one (WPART-22).
    let memory = partition
        .activation()
        .cell_arenas()
        .get(cell.cell.to_bits())
        .map_or(Value::Null, |arena| {
            json!({
                "used_bytes": arena.used_bytes(),
                "committed_bytes": arena.committed_bytes(),
            })
        });
    json!({
        "cell": cell_text(cell.cell),
        "memory": memory,
        "state": format!("{:?}", cell.state),
        "wanted": cell.wanted,
        "held": cell.held,
        "has_content": cell.has_content,
        "proxy_opacity": cell.proxy_opacity,
        "bytes": bytes,
        "bounds": bounds_json(cell.bounds),
    })
}

fn cells(inner: &Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let partition = &inner.partition;
    let bounds = match args.get("bounds") {
        Some(value) => Some(parse_bounds(Some(value), "/bounds")?),
        None => None,
    };
    let state = match args.str("state") {
        Some(name) => Some(parse_state(name, "/state")?),
        None => None,
    };
    let level = args.u64("level");
    let limit = integer_in(args, "limit", 100, 1..=MAX_LIST)? as usize;
    let mut all = Vec::new();
    partition.debug_cells(&mut all);
    let matching: Vec<&DebugCell> = all
        .iter()
        .filter(|cell| state.is_none_or(|state| cell.state == state))
        .filter(|cell| level.is_none_or(|level| u64::from(cell.cell.level()) == level))
        .filter(|cell| {
            bounds.is_none_or(|b| {
                cell.bounds.min.0.x <= b.max.0.x
                    && cell.bounds.max.0.x >= b.min.0.x
                    && cell.bounds.min.0.z <= b.max.0.z
                    && cell.bounds.max.0.z >= b.min.0.z
            })
        })
        .collect();
    let listed: Vec<Value> = matching
        .iter()
        .take(limit)
        .map(|cell| debug_cell_json(cell, partition))
        .collect();
    Ok(json!({
        "cells": listed,
        "total": matching.len(),
        "truncated": matching.len() > limit,
    }))
}

fn load_region(inner: &mut Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let bounds = parse_bounds(args.get("bounds"), "/bounds")?;
    let pin = inner.partition.pin_region(bounds);
    Ok(json!({
        "pin": pin.0,
        "ready": inner.partition.is_region_ready(bounds),
    }))
}

fn unpin(inner: &mut Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let pin = args.required_u64("pin")?;
    let found = u32::try_from(pin).is_ok_and(|pin| inner.partition.unpin(RegionPin(pin)));
    if !found {
        return Err(ToolError::not_found(
            format!("pin {pin}"),
            "world_grid lists the pinned regions.",
        ));
    }
    Ok(json!({ "ok": true }))
}

fn set_layer(inner: &mut Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let layers = inner.partition.layers();
    let id = args
        .u64("layer")
        .and_then(|id| u32::try_from(id).ok())
        .map(DataLayerId)
        .filter(|id| layers.get(*id).is_some());
    let Some(id) = id else {
        return Err(ToolError::not_found(
            "that data layer",
            "world_grid lists the world's layers.",
        ));
    };
    let state = match args.required_str("state")? {
        s if s.eq_ignore_ascii_case("inactive") => LayerState::Inactive,
        s if s.eq_ignore_ascii_case("loaded") => LayerState::Loaded,
        s if s.eq_ignore_ascii_case("active") => LayerState::Active,
        _ => {
            return Err(ToolError::invalid(
                "/state",
                "expected Inactive, Loaded or Active",
            ))
        }
    };
    let tick = inner.tick;
    inner
        .partition
        .set_layer_state(id, state, tick)
        .map_err(|err| ToolError::invalid("/layer", err.to_string()))?;
    Ok(json!({ "layer": id.0, "state": format!("{state:?}") }))
}

fn portal_json(portal: &PortalRecord, partition: &WorldPartition) -> Value {
    let graph = partition.portal_graph();
    json!({
        "id": portal.id.0,
        "from": portal.from.0,
        "to": portal.to.map(|to| to.0),
        "kind": format!("{:?}", portal.kind),
        // As text: a guid is 64 bits, more than a JSON number holds.
        "door": portal.door.map(|door| door.0.to_string()),
        "centre": pos_json(portal.centre),
        "openness": graph.portal_openness(portal.id),
        "sealed": graph.portal_sealed(portal.id),
        "host": graph.host(portal.from).map(cell_text),
        "interior_state": format!("{:?}", partition.interior_state(portal.from)),
    })
}

fn portals(inner: &Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let partition = &inner.partition;
    let limit = integer_in(args, "limit", 100, 1..=MAX_LIST)? as usize;
    let interior = match args.get("interior") {
        None => None,
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
                .map(InteriorId)
                .filter(|id| partition.portal_graph().host(*id).is_some())
                .ok_or_else(|| {
                    ToolError::not_found(
                        "that interior",
                        "world_portals without `interior` lists every portal and what it joins.",
                    )
                })?,
        ),
    };
    let matching: Vec<PortalRecord> = partition
        .manifest()
        .portals()
        .filter(|p| interior.is_none_or(|id| p.from == id || p.to == Some(id)))
        .collect();
    let listed: Vec<Value> = matching
        .iter()
        .take(limit)
        .map(|portal| portal_json(portal, partition))
        .collect();
    Ok(json!({
        "portals": listed,
        "total": matching.len(),
        "truncated": matching.len() > limit,
    }))
}

fn set_portal(inner: &mut Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let id = args.required_u64("portal")?;
    let found = u32::try_from(id)
        .ok()
        .and_then(|id| inner.partition.portal_graph().portal(PortalId(id)).copied());
    let Some(portal) = found else {
        return Err(ToolError::not_found(
            format!("portal {id}"),
            "world_portals lists the world's portals.",
        ));
    };
    let openness = number_in(args, "openness", 0.0..=1.0)?;
    let sealed = match args.get("sealed") {
        None => None,
        Some(Value::Bool(sealed)) => Some(*sealed),
        Some(_) => return Err(ToolError::invalid("/sealed", "expected true or false")),
    };
    if openness.is_none() && sealed.is_none() {
        return Err(ToolError::invalid(
            "/openness",
            "expected openness, sealed or both",
        ));
    }
    if openness.is_some() && portal.kind == PortalKind::Opening {
        return Err(ToolError::invalid(
            "/openness",
            format!("portal {id} is an Opening, which is always open; seal it instead"),
        ));
    }
    if let Some(openness) = openness {
        inner
            .partition
            .set_portal_openness(portal.id, openness as f32);
    }
    if let Some(sealed) = sealed {
        inner.partition.set_portal_sealed(portal.id, sealed);
    }
    Ok(portal_json(&portal, &inner.partition))
}

fn motion_json(motion: MotionModel) -> Value {
    match motion {
        MotionModel::Static => json!({ "kind": "static" }),
        MotionModel::Ground { max_speed_mps } => {
            json!({ "kind": "ground", "max_speed_mps": max_speed_mps })
        }
        MotionModel::Air {
            max_speed_mps,
            max_turn_rate_rad_s,
        } => json!({
            "kind": "air",
            "max_speed_mps": max_speed_mps,
            "max_turn_rate_rad_s": max_turn_rate_rad_s,
        }),
        MotionModel::Scripted => json!({ "kind": "scripted" }),
    }
}

fn sources(inner: &Inner, world: &mut World) -> Value {
    let mut query = world.query::<(Entity, &StreamingSource)>();
    let found: Vec<(Entity, StreamingSource)> = query
        .iter(world)
        .map(|(entity, source)| (entity, source.clone()))
        .collect();
    let planner_sources: Vec<_> = found
        .iter()
        .map(|(_, source)| source.planner_source())
        .collect();
    let mut ahead: Vec<DebugLookahead> = Vec::new();
    inner
        .partition
        .debug_lookahead(&planner_sources, &mut ahead);
    let listed: Vec<Value> = found
        .iter()
        .enumerate()
        .map(|(index, (entity, source))| {
            let name = inner
                .sources
                .iter()
                .find(|(_, e)| *e == entity)
                .map(|(name, _)| name.as_str());
            let path: Vec<Value> = ahead
                .iter()
                .filter(|sample| sample.source == index && sample.level == 0)
                .map(|sample| {
                    json!({ "t_s": sample.sample.time_s, "pos": pos_json(sample.sample.position) })
                })
                .collect();
            json!({
                "name": name,
                "entity": entity.to_bits().to_string(),
                "pos": pos_json(source.position),
                "velocity_m_s": [source.velocity_m_s.x, source.velocity_m_s.y, source.velocity_m_s.z],
                "priority": format!("{:?}", source.priority),
                "motion": motion_json(source.motion),
                "driving": inner.drives.iter().any(|drive| drive.entity == *entity),
                "predicted_path": path,
            })
        })
        .collect();
    json!({ "sources": listed })
}

fn drive_source(inner: &mut Inner, world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let name = args.required_str("name")?;
    if name.is_empty() || name.len() > 64 {
        return Err(ToolError::invalid("/name", "expected 1 to 64 characters"));
    }
    let Some(Value::Array(points)) = args.get("path") else {
        return Err(ToolError::invalid("/path", "expected a list of positions"));
    };
    if points.is_empty() || points.len() > MAX_PATH_POINTS {
        return Err(ToolError::invalid(
            "/path",
            format!("expected 1 to {MAX_PATH_POINTS} positions"),
        ));
    }
    let mut path = Vec::with_capacity(points.len());
    for (i, point) in points.iter().enumerate() {
        path.push(parse_pos(Some(point), &format!("/path/{i}"))?);
    }
    let speed = number_in(args, "speed_mps", 0.0..=2_000.0)?.unwrap_or(0.0);
    let priority = match args.str("priority") {
        None => None,
        Some(text) => Some(
            [
                SourcePriority::Player,
                SourcePriority::Cinematic,
                SourcePriority::Camera,
                SourcePriority::Server,
                SourcePriority::Editor,
            ]
            .into_iter()
            .find(|p| format!("{p:?}").eq_ignore_ascii_case(text))
            .ok_or_else(|| {
                ToolError::invalid(
                    "/priority",
                    "expected Player, Cinematic, Camera, Server or Editor",
                )
            })?,
        ),
    };
    let air = match args.str("motion").unwrap_or("ground") {
        "ground" => false,
        "air" => true,
        _ => return Err(ToolError::invalid("/motion", "expected ground or air")),
    };
    // A source the world no longer has is made again.
    let known = inner
        .sources
        .get(name)
        .copied()
        .filter(|entity| world.get::<StreamingSource>(*entity).is_some());
    let (entity, created) = match known {
        Some(entity) => (entity, false),
        None => {
            let entity = world.spawn();
            let source = StreamingSource::new(path[0], priority.unwrap_or(SourcePriority::Player));
            world
                .insert(entity, source)
                .map_err(|err| ToolError::failed(format!("the source was not made: {err}")))?;
            inner.sources.insert(name.to_string(), entity);
            (entity, true)
        }
    };
    inner.drives.retain(|drive| drive.entity != entity);
    let dt = inner.dt;
    let Some(source) = world.get_mut::<StreamingSource>(entity) else {
        return Err(ToolError::failed("the source is gone"));
    };
    if let Some(priority) = priority {
        source.priority = priority;
    }
    let mut metres = 0.0;
    let mut from = source.position.0;
    for point in &path {
        let (dx, dy, dz) = (point.0.x - from.x, point.0.y - from.y, point.0.z - from.z);
        metres += (dx * dx + dy * dy + dz * dz).sqrt();
        from = point.0;
    }
    let driving = speed > 0.0 && metres > 0.0;
    if driving {
        source.motion = if air {
            MotionModel::Air {
                max_speed_mps: speed as f32,
                max_turn_rate_rad_s: 0.5,
            }
        } else {
            MotionModel::Ground {
                max_speed_mps: speed as f32,
            }
        };
        inner.drives.push(Drive {
            entity,
            path,
            next: 0,
            speed_mps: speed,
        });
    } else {
        // No speed: the source is put at the path's end and stands there.
        source.position = WorldPos(from);
        source.velocity_m_s = Vec3::new(0.0, 0.0, 0.0);
        source.motion = MotionModel::Static;
    }
    let pos = world
        .get::<StreamingSource>(entity)
        .map_or(WorldPos(from), |source| source.position);
    Ok(json!({
        "name": name,
        "entity": entity.to_bits().to_string(),
        "created": created,
        "pos": pos_json(pos),
        "driving": driving,
        "path_m": metres,
        "ticks": if driving { (metres / (speed * dt)).ceil() as u64 } else { 0 },
    }))
}

fn remove_source(inner: &mut Inner, world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let name = args.required_str("name")?;
    let Some(entity) = inner.sources.remove(name) else {
        return Err(ToolError::not_found(
            format!("source `{name}`"),
            "world_sources lists the sources; only one made by world_drive_source has a name.",
        ));
    };
    inner.drives.retain(|drive| drive.entity != entity);
    // Gone already is as good as removed.
    let _ = world.despawn(entity);
    Ok(json!({ "ok": true }))
}

fn streaming_stats(inner: &Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let partition = &inner.partition;
    let limit = integer_in(args, "pop_in_limit", 100, 0..=MAX_LIST)? as usize;
    let stats = partition.stats();
    let budgets: Vec<Value> = stats
        .budget_monitors(partition.planner().config())
        .iter()
        .map(|monitor| {
            json!({
                "name": monitor.name,
                "value": monitor.value,
                "limit": monitor.limit,
                "status": format!("{:?}", monitor.status()),
            })
        })
        .collect();
    let pop_ins: Vec<String> = partition.pop_ins().take(limit).map(cell_text).collect();
    let mut out = stats_json(&stats);
    out["budgets"] = json!(budgets);
    out["pop_in_cells"] = json!(pop_ins);
    Ok(out)
}

fn timeline(inner: &Inner, args: Args<'_>) -> Result<Value, ToolError> {
    let last = integer_in(args, "last", 100, 1..=MAX_LIST)? as usize;
    let since = args.u64("since_tick").unwrap_or(0);
    let cell = match args.str("cell") {
        Some(text) => Some(parse_cell(text, "/cell")?),
        None => None,
    };
    let matching: Vec<_> = inner
        .partition
        .timeline()
        .filter(|t| t.tick >= since && cell.is_none_or(|cell| t.cell == cell))
        .collect();
    let skip = matching.len().saturating_sub(last);
    let listed: Vec<Value> = matching[skip..]
        .iter()
        .map(|t| {
            json!({
                "tick": t.tick,
                "cell": cell_text(t.cell),
                "from": format!("{:?}", t.from),
                "to": format!("{:?}", t.to),
            })
        })
        .collect();
    Ok(json!({ "transitions": listed, "total": matching.len(), "truncated": skip > 0 }))
}

fn pin_bounds(inner: &Inner, pin: RegionPin) -> Option<DAabb> {
    inner
        .partition
        .planner()
        .pins()
        .find(|(p, _)| *p == pin)
        .map(|(_, bounds)| bounds)
}

/// Steps the session until the driven sources have arrived, every tracked cell is active, every
/// interior a source sees or stands in is active and, when a pin is given, its region is ready.
fn run_until(session: &mut dyn SessionMut, args: Args<'_>) -> Result<Value, ToolError> {
    let shared = partition_of(session)?;
    let max = integer_in(args, "max_ticks", MAX_STEP, 1..=MAX_STEP)?;
    let pin = match args.get("pin") {
        None => None,
        Some(value) => {
            let bounds = value
                .as_u64()
                .and_then(|pin| u32::try_from(pin).ok())
                .and_then(|pin| pin_bounds(&shared.lock(), RegionPin(pin)));
            Some(bounds.ok_or_else(|| {
                ToolError::not_found("that pin", "world_grid lists the pinned regions.")
            })?)
        }
    };
    let before = shared.lock().partition.stats();
    let mut ticks = 0;
    let mut reached = false;
    while ticks < max && !reached {
        // The lock is free while the session steps: its `world.stream` system takes it.
        session.step_ticks(1);
        ticks += 1;
        let inner = shared.lock();
        let stats = inner.partition.stats();
        let settled = stats.cells.iter().sum::<u32>() == stats.cells_in(CellState::Active)
            && stats.pop_ins_now == 0
            && stats.interior_pop_ins_now == 0;
        reached = inner.drives.is_empty()
            && settled
            && inner.partition.layers_settled()
            && pin.is_none_or(|bounds| inner.partition.is_region_ready(bounds));
    }
    let inner = shared.lock();
    let stats = inner.partition.stats();
    Ok(json!({
        "ticks": ticks,
        "reached": reached,
        "tick": inner.tick,
        "during": totals_json(&stats, &before),
        "now": stats_json(&stats),
    }))
}

fn vec3_schema(description: &str) -> Value {
    json!({
        "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3,
        "description": description
    })
}

fn bounds_schema(description: &str) -> Value {
    json!({
        "type": "object",
        "description": description,
        "properties": {
            "min": vec3_schema("The low corner [x, y, z] in metres."),
            "max": vec3_schema("The high corner [x, y, z] in metres.")
        },
        "required": ["min", "max"],
        "additionalProperties": false
    })
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

impl AgentSurface for WorldSurface {
    fn namespace(&self) -> &'static str {
        "world"
    }

    fn summary(&self) -> &'static str {
        "A session's streamed world: generate one, place and drive streaming sources, pin regions, switch data layers, open and seal portals, and read cells, portals, streaming stats, the state timeline and pop-ins."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let cell = || json!({ "type": "string", "description": "A cell as level/x/y/slab, as the other world_* tools print it." });
        vec![
            ToolDesc::new(
                "world_setup",
                "Give a session a streamed world",
                "Generates a world in a session and streams it: a square of 128 m leaf cells centred on the origin, each with a few entities, read from a scripted disk that answers after a set number of ticks, or with disk io from a real IO service that the io_* tools then read. A system then runs world partition on every tick the session steps. Nothing loads until a source is placed (world_drive_source) or a region is pinned (world_load_region). Call it once per session before the other world_* tools. Returns the world's bounds and the settings in use.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"bounds": {"type": "object", "properties": {"max": {"type": "array", "items": {"type": "number"}}, "min": {"type": "array", "items": {"type": "number"}}}}, "cells": {"type": "integer"}, "disk": {"type": "string"}, "entities": {"type": "integer"}, "layers": {"type": "array"}, "leaf_size_m": {"type": "number"}, "load_radius_m": {"type": "number"}, "lookahead_s": {"type": "number"}, "max_resident_cells": {"type": "integer"}, "role": {"type": "string"}, "rooms": {"type": "integer"}, "session": {"type": "string"}}, "required": ["bounds", "cells", "disk", "entities", "layers", "leaf_size_m", "load_radius_m", "lookahead_s", "max_resident_cells", "role", "session"]}))
            .example("A 2 km square on a slow disk", json!({ "session": "s1", "cells_per_side": 16, "read_latency_ticks": 20 }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "cells_per_side": { "type": "integer", "minimum": 2, "maximum": 64, "description": "Leaf cells along each side; even. Default 16 (2,048 m)." },
                    "entities_per_cell": { "type": "integer", "minimum": 0, "maximum": 64, "description": "Default 4." },
                    "layer_entities_per_cell": { "type": "integer", "minimum": 0, "maximum": 16, "description": "When not 0, the world has data layer 1 with this many more entities in every cell. Default 0." },
                    "rooms": { "type": "integer", "minimum": 0, "maximum": MAX_ROOMS, "description": "Interiors: this many rooms, numbered from 1, each in the middle of a leaf cell of its own (nearest the origin first) with one static mesh and one closed door to the exterior, which world_portals lists. At most one a cell. Default 0." },
                    "disk": { "enum": ["scripted", "io"], "description": "scripted (the default): a disk that answers after read_latency_ticks, the same every run. io: a real IO service over memory, reading on its own threads, which the io_* tools then read with this session." },
                    "read_latency_ticks": { "type": "integer", "minimum": 0, "maximum": 600, "description": "Ticks a read takes on the scripted disk. Default 2." },
                    "read_jitter_ticks": { "type": "integer", "minimum": 0, "maximum": 600, "description": "Up to this many more ticks per read, from the seed. Default 0." },
                    "seed": { "type": "integer", "minimum": 0, "description": "Seed for the disk's jitter. Default 0." },
                    "role": { "enum": ["client", "server"], "description": "A server looks ahead a second at most and never moves its origin. Default client." },
                    "load_radius_m": { "type": "number", "minimum": 1, "maximum": 20000, "description": "Load radius of the leaf cells. Default: the engine's (384)." },
                    "lookahead_s": { "type": "number", "minimum": 0, "maximum": 16, "description": "Seconds a moving ground source is looked ahead of; twice that in the air. Default: the engine's (4)." },
                    "max_resident_cells": { "type": "integer", "minimum": 1, "maximum": 100000, "description": "Default: the engine's." }
                }),
                &["session"],
            )),
            ToolDesc::new(
                "world_grid",
                "Read the world's grid",
                "Returns the cell grid (leaf size, levels, extent), the number of cells with content, the partition's tick, the local origin, the data layers with their states, and the pinned regions.",
                Permission::WorldRead,
            )
            .example("The grid of s1", json!({ "session": "s1" }))
            .input(object(json!({ "session": session_arg() }), &["session"])),
            ToolDesc::new(
                "world_cell_at",
                "Find the cell at a position",
                "Returns the cell of a level that holds a position: its id, bounds, whether the world has content there, its stored bytes and its streaming state.",
                Permission::WorldRead,
            )
            .example("The leaf cell at the origin", json!({ "session": "s1", "pos": [0, 0, 0] }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "pos": vec3_schema("A world position [x, y, z] in metres."),
                    "level": { "type": "integer", "minimum": 0, "maximum": 15, "description": "Grid level; 0 is the leaves. Default 0." }
                }),
                &["session", "pos"],
            )),
            ToolDesc::new(
                "world_cells",
                "List the cells being streamed",
                "Lists every cell the partition is doing anything with (requested, loaded, activating, active, deactivating, unloading, or wanted), ascending by id, with its state, bytes, bounds and what its arena holds (`memory`, used and committed bytes; null for a cell with none). Cells that are unloaded and not wanted are not listed. Filter by a box on the ground, a state or a level.",
                Permission::WorldRead,
            )
            .example("The active cells", json!({ "session": "s1", "state": "Active" }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "bounds": bounds_schema("Only cells whose bounds touch this box on the ground (y is ignored)."),
                    "state": { "enum": ["Unloaded", "Requested", "Loaded", "Activating", "Active", "Deactivating", "Unloading"] },
                    "level": { "type": "integer", "minimum": 0, "maximum": 15 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST, "description": "Default 100." }
                }),
                &["session"],
            )),
            ToolDesc::new(
                "world_load_region",
                "Pin a region so it loads",
                "Pins a box: from the next tick every cell whose content can reach into it loads and stays, whatever the sources do, until world_unpin. Returns the pin and whether the region is ready now. It does not step the session: step it (world_run_until with the pin, or session_step) and the cells arrive.",
                Permission::WorldWrite,
            )
            .example("Pin 256 m around a landing point", json!({ "session": "s1", "bounds": { "min": [400, 0, 400], "max": [656, 50, 656] } }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "bounds": bounds_schema("The region to load.")
                }),
                &["session", "bounds"],
            )),
            ToolDesc::new(
                "world_unpin",
                "Let a pinned region go",
                "Removes a pin made by world_load_region. Its cells unload over the next ticks unless a source keeps them.",
                Permission::WorldWrite,
            )
            .example("Release pin 0", json!({ "session": "s1", "pin": 0 }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "pin": { "type": "integer", "minimum": 0 }
                }),
                &["session", "pin"],
            )),
            ToolDesc::new(
                "world_set_layer",
                "Set a data layer's state",
                "Sets a data layer to Inactive, Loaded or Active. Cells follow over the next ticks: new cells load with it, and active cells gain or lose only that layer's entities.",
                Permission::WorldWrite,
            )
            .example("Turn layer 1 on", json!({ "session": "s1", "layer": 1, "state": "Active" }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "layer": { "type": "integer", "minimum": 0, "description": "The layer's id, as world_grid lists it." },
                    "state": { "enum": ["Inactive", "Loaded", "Active"] }
                }),
                &["session", "layer", "state"],
            )),
            ToolDesc::new(
                "world_portals",
                "List the portals of interiors",
                "Lists the world's portals, ascending by id: the doors and openings that join interiors to the exterior and to each other. Each has its id, the interior it belongs to (`from`), the one on the other side (`to`; null for the exterior), its kind (Door or Opening), its door entity's guid as text (null without one), its centre, how open it is (0 closed to 1; an Opening is always 1), whether it is sealed, the host cell of `from` and that interior's streaming state. `total` counts every match when `truncated` says the list was cut.",
                Permission::WorldRead,
            )
            .example("The portals of s1", json!({ "session": "s1" }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "interior": { "type": "integer", "minimum": 0, "description": "Only the portals that join this interior, on either side." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST, "description": "Default 100." }
                }),
                &["session"],
            )),
            ToolDesc::new(
                "world_set_portal",
                "Open, close or seal a portal",
                "Sets how open a door is, whether a portal is sealed, or both; give at least one. An interior behind open portals becomes active from further away, and streaming never looks through a sealed one. An Opening is always open: it takes sealed only. Interiors follow over the next ticks (world_run_until, session_step). Returns the portal as world_portals lists it.",
                Permission::WorldWrite,
            )
            .example("Open door 1", json!({ "session": "s1", "portal": 1, "openness": 1 }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "portal": { "type": "integer", "minimum": 0, "description": "The portal's id, as world_portals lists it." },
                    "openness": { "type": "number", "minimum": 0, "maximum": 1, "description": "0 closed, 1 fully open. A Door only." },
                    "sealed": { "type": "boolean" }
                }),
                &["session", "portal"],
            )),
            ToolDesc::new(
                "world_sources",
                "List the streaming sources",
                "Lists every streaming source in the session's world: its name when world_drive_source made it, position, velocity, priority, motion model, whether it is being driven, and where the planner expects it over its look-ahead time.",
                Permission::WorldRead,
            )
            .example("The sources of s1", json!({ "session": "s1" }))
            .input(object(json!({ "session": session_arg() }), &["session"])),
            ToolDesc::new(
                "world_drive_source",
                "Place or drive a streaming source",
                "Makes a named streaming source, or takes the one with that name, and moves it. With a speed, the source travels the path at that speed, a step every tick the session steps (a new source starts at the first point; an existing one sets off from where it is), with its velocity set so the planner looks ahead of it. With no speed it is put at the last point and stands there. Returns the length of the trip in metres and ticks. It does not step the session: world_run_until runs until the source arrives.",
                Permission::WorldWrite,
            )
            .example("Drive east at 60 m/s", json!({ "session": "s1", "name": "car", "path": [[-900, 0, 0], [900, 0, 0]], "speed_mps": 60 }))
            .example("Stand at the origin", json!({ "session": "s1", "name": "player", "path": [[0, 0, 0]] }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "name": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "path": { "type": "array", "minItems": 1, "maxItems": MAX_PATH_POINTS, "items": vec3_schema("A world position [x, y, z] in metres.") },
                    "speed_mps": { "type": "number", "minimum": 0, "maximum": 2000, "description": "Metres per second along the path. 0 or absent: stand at the last point." },
                    "motion": { "enum": ["ground", "air"], "description": "The planner's motion model for a driven source. Default ground." },
                    "priority": { "enum": ["Player", "Cinematic", "Camera", "Server", "Editor"], "description": "Default Player for a new source; unchanged for an existing one." }
                }),
                &["session", "name", "path"],
            )),
            ToolDesc::new(
                "world_remove_source",
                "Remove a streaming source",
                "Despawns a source made by world_drive_source. The cells only it kept unload over the next ticks.",
                Permission::WorldWrite,
            )
            .example("Remove the car", json!({ "session": "s1", "name": "car" }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "name": { "type": "string", "minLength": 1, "maxLength": 64 }
                }),
                &["session", "name"],
            )),
            ToolDesc::new(
                "world_streaming_stats",
                "Read the streaming stats",
                "Returns the partition's numbers after its last tick: cells in each state, bytes in flight, live entities, the cells missing now (pop-ins: content cells inside a source's load radius that are not active; holes: those with no proxy shown either), totals since the world was set up (pop-in events and cell-ticks, deadlines met and missed, reads, failures, cells and entities in and out, origin shifts), the two budgets with their status, and the cells popping in now.",
                Permission::WorldRead,
            )
            .example("The stats of s1", json!({ "session": "s1" }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "pop_in_limit": { "type": "integer", "minimum": 0, "maximum": MAX_LIST, "description": "Most pop-in cells to list. Default 100." }
                }),
                &["session"],
            )),
            ToolDesc::new(
                "world_timeline",
                "Read the cell state timeline",
                "Returns the newest cell state changes (the partition keeps the last 4,096), oldest first: the tick, the cell, and the states it left and entered. Filter by cell or from a tick.",
                Permission::WorldRead,
            )
            .example("The last 20 changes", json!({ "session": "s1", "last": 20 }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "last": { "type": "integer", "minimum": 1, "maximum": MAX_LIST, "description": "Default 100." },
                    "since_tick": { "type": "integer", "minimum": 0 },
                    "cell": cell()
                }),
                &["session"],
            )),
            ToolDesc::new(
                "world_run_until",
                "Run until streaming settles",
                "Steps the session's fixed ticks, at least one, until every driven source has arrived, every cell the partition tracks is active with none popping in, every interior a source sees or stands in is active and every data layer switch has reached its cells, and, when a pin is given, its region is ready. Everything in the session's world steps with it, exactly as session_step would. Returns the ticks run, whether it got there, the totals during the run (pop-ins, holes, deadlines, cells and entities in and out) and the stats now. One call runs at most 10,000 ticks; when reached is false, call again.",
                Permission::SessionManage,
            )
            .example("Run the drive to its end", json!({ "session": "s1" }))
            .input(object(
                json!({
                    "session": session_arg(),
                    "pin": { "type": "integer", "minimum": 0, "description": "Also wait for this pinned region to be ready." },
                    "max_ticks": { "type": "integer", "minimum": 1, "maximum": MAX_STEP, "description": "Stop after this many ticks. Default and most: 10,000." }
                }),
                &["session"],
            )),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let id = args.required_str("session")?;
        let value = self.sessions.with_session(id, |session| match tool {
            "world_setup" => setup(session, args),
            "world_run_until" => run_until(session, args),
            _ => {
                let shared = partition_of(session)?;
                let world = world_of(session)?;
                let mut guard = shared.lock();
                let inner = &mut *guard;
                match tool {
                    "world_grid" => Ok(grid(inner)),
                    "world_cell_at" => cell_at(inner, args),
                    "world_cells" => cells(inner, args),
                    "world_load_region" => load_region(inner, args),
                    "world_unpin" => unpin(inner, args),
                    "world_set_layer" => set_layer(inner, args),
                    "world_portals" => portals(inner, args),
                    "world_set_portal" => set_portal(inner, args),
                    "world_sources" => Ok(sources(inner, world)),
                    "world_drive_source" => drive_source(inner, world, args),
                    "world_remove_source" => remove_source(inner, world, args),
                    "world_streaming_stats" => streaming_stats(inner, args),
                    "world_timeline" => timeline(inner, args),
                    _ => Err(ToolError::not_found(
                        format!("tool `{tool}`"),
                        "surface_describe lists the world_* tools.",
                    )),
                }
            }
        })?;
        Ok(ToolOutput::new(value))
    }
}
