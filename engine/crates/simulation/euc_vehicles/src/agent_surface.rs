//! `vehicles_*`: the vehicles of each headless session (VEH-11): spawn one, drive it, read what it
//! does, change its description and damage it; and standard manoeuvres in a world of their own.
//!
//! It lives here behind the `tools` feature and reaches sessions through the host's
//! [`SessionAccess`] (MCP-15); `euc_engine_mcp` registers it. A session has no vehicles until
//! `vehicles_spawn` first makes one, which installs physics and the vehicles plugin where they are
//! missing. A tool that only reads leaves the session's state hash as it was.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Arc;

use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, Resource, SystemDesc, World};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, ShapeRef, Velocity, WorldTransform,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::manoeuvre::{run, Course, Drivable, Manoeuvre, Run};
use crate::model::vec3;
use crate::{
    damage_vehicle, examples, predict_vehicle, spawn_vehicle, vehicle_capabilities,
    ExternalVehicle, Fidelity, GearRequest, Vehicle, VehicleDamage, VehicleDesc, VehicleError,
    VehicleInput, VehicleLod, VehicleModel, VehicleModels, VehicleSpawn, VehicleTelemetry,
    VehiclesPlugin, DAMAGE, LOD, SIMULATE,
};

/// The most bytes of a description written out in a call.
const MOST_DESC_BYTES: usize = 64 * 1024;
/// The most ticks an input is held for: a minute at 60 Hz.
const MOST_HELD_TICKS: u64 = 3600;
/// The most inputs a path is predicted from.
const MOST_INPUTS: u64 = 600;
/// The most ticks that are kept of a vehicle, and the most vehicles they are kept of.
const MOST_RECORDED: usize = 600;
const MOST_TRACKS: usize = 8;
/// As far from the origin as a vehicle is put or looked for, in metres.
const FARTHEST_M: f64 = 1.0e6;

const HOLD: &str = "vehicles.tools.hold";
const RECORD: &str = "vehicles.tools.record";

/// The module's invariants, as its spec gives them to whoever changes it.
const INVARIANTS: [&str; 7] = [
    "step_vehicle is pure: what it answers depends only on its arguments.",
    "All that a vehicle's next step reads is in Wheels (within its rounding, in VehicleNetState) and in the state of its chassis body.",
    "Wheels read the last published physics snapshot, and the motion of dynamic ground between two steps; never a world in the middle of a step.",
    "Forces are applied in entity order, whatever order the threads end in.",
    "Nothing allocates on the tick.",
    "No NaN or infinity leaves the module. A description that is not valid is refused when it is loaded.",
    "How a vehicle handles changes only through its description, never through a hidden constant.",
];

/// Reads and drives the vehicles of sessions.
pub struct VehiclesSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl VehiclesSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

/// An input that `vehicles_set_input` holds on a vehicle. It is a component, so a snapshot of the
/// session has it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct HeldInput {
    input: VehicleInput,
    left: u32,
}

impl Component for HeldInput {}

fn hold(world: &mut World, held: &mut Vec<(Entity, HeldInput)>) {
    held.clear();
    held.extend(
        world
            .query::<(Entity, &'static HeldInput)>()
            .iter(world)
            .map(|(entity, held)| (entity, *held)),
    );
    held.sort_unstable_by_key(|(entity, _)| entity.to_bits());
    for (entity, held) in held.iter() {
        // They are alive, so neither can fail.
        let _ = world.insert(
            *entity,
            if held.left > 0 {
                held.input
            } else {
                VehicleInput::default()
            },
        );
        if held.left == 0 {
            let _ = world.remove::<HeldInput>(*entity);
        } else if let Some(slot) = world.get_mut::<HeldInput>(*entity) {
            slot.left -= 1;
            // Asked for once.
            slot.input.gear_request = GearRequest::None;
        }
    }
}

/// What the vehicles that were asked about did in the last ticks. It is a resource, outside of a
/// session's state: a restore neither changes it nor takes it back.
#[derive(Default)]
struct Recorder {
    /// The one asked about longest ago first.
    tracks: Vec<(Entity, VecDeque<VehicleTelemetry>)>,
}

impl Resource for Recorder {}

impl Recorder {
    /// Keeps `vehicle` from now on, in place of the one asked about longest ago if there are too
    /// many.
    fn follow(world: &mut World, vehicle: Entity) {
        if world.resource::<Self>().is_none() {
            world.insert_resource(Self::default());
        }
        if !world.system_names().any(|name| name == RECORD) {
            world.add_system_after(
                DAMAGE,
                SystemDesc {
                    name: RECORD,
                    reads: &[],
                    writes: &[],
                },
                Self::record,
            );
        }
        let Some(recorder) = world.resource_mut::<Self>() else {
            return;
        };
        let tracks = &mut recorder.tracks;
        let track = match tracks.iter().position(|(entity, _)| *entity == vehicle) {
            Some(index) => tracks.remove(index),
            None => {
                if tracks.len() == MOST_TRACKS {
                    tracks.remove(0);
                }
                (vehicle, VecDeque::new())
            }
        };
        tracks.push(track);
    }

    fn record(world: &mut World) {
        let Some(mut recorder) = world.resource_mut::<Self>().map(std::mem::take) else {
            return;
        };
        recorder.tracks.retain_mut(|(vehicle, track)| {
            let Some(now) = world.get::<VehicleTelemetry>(*vehicle) else {
                return world.is_alive(*vehicle);
            };
            if track.len() == MOST_RECORDED {
                track.pop_front();
            }
            track.push_back(*now);
            true
        });
        if let Some(slot) = world.resource_mut::<Self>() {
            *slot = recorder;
        }
    }
}

fn failed(err: impl std::fmt::Display) -> ToolError {
    ToolError::failed(err.to_string())
}

fn installed(world: &World) -> bool {
    world.system_names().any(|name| name == SIMULATE)
}

/// Installs physics and vehicles on `world` where they are missing: deterministic, at the session's
/// tick rate.
fn install(world: &mut World, tick_hz: u32) -> Result<(), ToolError> {
    if world.resource::<PhysicsWorld>().is_none() {
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            tick_hz,
            ..PhysicsWorldDesc::default()
        })
        .install(world)
        .map_err(failed)?;
    }
    if !installed(world) {
        VehiclesPlugin.install(world).map_err(failed)?;
    }
    // From the start, for a type that is new to a world changes the hash of the same state.
    world.register_reflected::<HeldInput>("euc_vehicles::HeldInput");
    Ok(())
}

/// The vehicle that `/entity` names.
fn vehicle(world: &World, args: Args<'_>) -> Result<(Entity, Vehicle), ToolError> {
    let id = args.required_str("entity")?;
    let entity = Entity::from_agent_id(id)
        .ok_or_else(|| ToolError::invalid("/entity", "expected an entity id such as `0v1`"))?;
    // A dead entity has no components.
    let vehicle = world.get::<Vehicle>(entity).copied().ok_or_else(|| {
        ToolError::not_found(
            format!("vehicle `{id}`"),
            "Call vehicles_list for the session's vehicles, or vehicles_spawn for one.",
        )
    })?;
    if !installed(world) {
        return Err(ToolError::not_found(
            "the vehicles plugin",
            "Nothing simulates vehicles in this session; vehicles_spawn adds it.",
        ));
    }
    Ok((entity, vehicle))
}

/// Refuses a vehicle that something else drives.
fn not_external(world: &World, vehicle: Entity) -> Result<(), ToolError> {
    match world.get::<ExternalVehicle>(vehicle) {
        None => Ok(()),
        Some(_) => Err(ToolError::invalid(
            "/entity",
            "this vehicle is a client's: what its server and its driver say moves it",
        )),
    }
}

fn model_of(world: &World, vehicle: Vehicle) -> Result<&VehicleModel, ToolError> {
    world
        .resource::<VehicleModels>()
        .and_then(|models| models.get(vehicle.model))
        .ok_or_else(|| {
            ToolError::not_found(
                format!("vehicle model {}", vehicle.model),
                "The vehicle's model is not loaded.",
            )
        })
}

/// A description as a call names it.
enum Named {
    Loaded(AssetId),
    Written(Box<VehicleDesc>),
}

impl Named {
    /// An example's name, a model's asset id, or RON.
    fn read(text: &str, pointer: &str) -> Result<Self, ToolError> {
        if text.len() > MOST_DESC_BYTES {
            return Err(ToolError::invalid(
                pointer,
                format!(
                    "{} bytes of description; the most is {MOST_DESC_BYTES}",
                    text.len()
                ),
            ));
        }
        let example = examples::ALL.iter().find(|(name, _)| *name == text);
        if let (None, Some(id)) = (example, AssetId::parse(text)) {
            return Ok(Self::Loaded(id));
        }
        let ron = example.map_or(text, |(_, ron)| ron);
        if example.is_none() && !text.contains('(') {
            let names: Vec<&str> = examples::ALL.iter().map(|(name, _)| *name).collect();
            return Err(ToolError::invalid(
                pointer,
                format!(
                    "expected an example ({}), the asset id of a loaded model, or a description in RON",
                    names.join(", ")
                ),
            ));
        }
        VehicleDesc::from_ron(ron)
            .map(|desc| Self::Written(Box::new(desc)))
            .map_err(|err| ToolError::invalid(pointer, err.to_string()))
    }
}

fn unknown_model(id: AssetId) -> ToolError {
    ToolError::not_found(
        format!("vehicle model {id}"),
        "The session has loaded none under this id; vehicles_list names the ones in use.",
    )
}

/// The id of the model that a call names. A description that is written out is loaded, under an id
/// of its own: the same one while the model under it is still as it was written.
fn load(world: &mut World, named: Named) -> Result<AssetId, ToolError> {
    let models = world
        .resource_mut::<VehicleModels>()
        .ok_or_else(|| ToolError::failed("the vehicles plugin keeps no models"))?;
    match named {
        Named::Loaded(id) if models.get(id).is_some() => Ok(id),
        Named::Loaded(id) => Err(unknown_model(id)),
        Named::Written(desc) => {
            let model = VehicleModel::new(*desc)
                .map_err(|err| ToolError::invalid("/desc", err.to_string()))?;
            let text = model.desc().to_ron().map_err(failed)?;
            let first = AssetId::from_path(&text);
            for copy in 0u32.. {
                let id = if copy == 0 {
                    first
                } else {
                    AssetId::derive(first, &copy.to_string())
                };
                match models.get(id) {
                    Some(loaded) if loaded.desc() != model.desc() => {}
                    Some(_) => return Ok(id),
                    None => {
                        models.insert(id, model);
                        return Ok(id);
                    }
                }
            }
            Err(ToolError::failed("no id is left for the model"))
        }
    }
}

fn pointer(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

/// Merges a patch into a description as JSON. As a JSON merge patch does, an object changes the
/// fields it names; and it changes the elements of a list that it numbers. `null` takes out what may
/// be left out.
fn merge(target: &mut Value, patch: &Value, path: &str) -> Result<(), ToolError> {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            if let Some(key) = patch.keys().find(|key| !target.contains_key(*key)) {
                // Every field of a structure is there. What has one key may be a variant.
                if target.len() > 1 {
                    return Err(ToolError::invalid(
                        pointer(path, key),
                        "a description has no such field",
                    ));
                }
                *target = patch.clone();
                return Ok(());
            }
            for (key, value) in patch {
                if let Some(slot) = target.get_mut(key) {
                    merge(slot, value, &pointer(path, key))?;
                }
            }
        }
        (Value::Array(target), Value::Object(patch)) => {
            let count = target.len();
            for (key, value) in patch {
                let path = pointer(path, key);
                let slot = key.parse::<usize>().ok().and_then(|at| target.get_mut(at));
                let slot = slot.ok_or_else(|| {
                    ToolError::invalid(
                        path.as_str(),
                        format!("expected the number of one of {count} elements, from 0"),
                    )
                })?;
                merge(slot, value, &path)?;
            }
        }
        (target, patch) => *target = patch.clone(),
    }
    Ok(())
}

/// The patch that [`merge`] makes `to` with out of `from`; `None` if they are the same.
fn difference(from: &Value, to: &Value) -> Option<Value> {
    if from == to {
        return None;
    }
    match (from, to) {
        (Value::Object(a), Value::Object(b)) if a.keys().eq(b.keys()) => {
            let changed = b
                .iter()
                .filter_map(|(key, to)| Some((key.clone(), difference(&a[key], to)?)));
            Some(Value::Object(changed.collect()))
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            let changed = a
                .iter()
                .zip(b)
                .enumerate()
                .filter_map(|(at, (from, to))| Some((at.to_string(), difference(from, to)?)));
            Some(Value::Object(changed.collect()))
        }
        _ => Some(to.clone()),
    }
}

/// Where `given` has a field that `read`, what was understood of it, has not.
fn unknown_field(given: &Value, read: &Value, path: &str) -> Option<String> {
    match (given, read) {
        (Value::Object(given), Value::Object(read)) => given.iter().find_map(|(key, value)| {
            let path = pointer(path, key);
            match read.get(key) {
                Some(read) => unknown_field(value, read, &path),
                None => Some(path),
            }
        }),
        (Value::Array(given), Value::Array(read)) => given
            .iter()
            .zip(read)
            .enumerate()
            .find_map(|(at, (given, read))| unknown_field(given, read, &format!("{path}/{at}"))),
        _ => None,
    }
}

/// `model` with its description patched, and the patch that takes it back.
fn tuned(model: &VehicleModel, patch: &Value) -> Result<(VehicleModel, Value), ToolError> {
    let old = &**model.desc();
    let before = serde_json::to_value(old).map_err(failed)?;
    let mut after = before.clone();
    merge(&mut after, patch, "/patch")?;
    let desc: VehicleDesc = serde_json::from_value(after.clone())
        .map_err(|err| ToolError::invalid("/patch", err.to_string()))?;
    let read = serde_json::to_value(&desc).map_err(failed)?;
    if let Some(path) = unknown_field(&after, &read, "/patch") {
        return Err(ToolError::invalid(path, "a description has no such field"));
    }
    if desc.chassis.collider != old.chassis.collider {
        return Err(ToolError::invalid(
            "/patch/chassis/collider",
            "a patch cannot load another shape; spawn a vehicle of a model that has it",
        ));
    }
    // The box that stands for a description without a shape follows its size; any other shape was
    // loaded, and stays.
    let boxed = |desc: &VehicleDesc| ShapeRef::Box {
        half_extents: vec3(desc.chassis.half_extents_m),
    };
    let mut collider: Collider = model.collider().clone();
    if old.chassis.collider.is_none() && collider.shape == boxed(old) {
        collider.shape = boxed(&desc);
    }
    let model = VehicleModel::with_collider(desc, collider)
        .map_err(|err| ToolError::invalid("/patch", err.to_string()))?;
    let back = difference(&read, &before).unwrap_or_else(|| json!({}));
    Ok((model, back))
}

fn number(args: Args<'_>, key: &str, or: f32) -> f32 {
    args.f64(key).map_or(or, |v| v as f32)
}

fn triple(value: &Value, pointer: &str) -> Result<WorldPos, ToolError> {
    let mut out = [0.0; 3];
    for (slot, item) in out.iter_mut().zip(value.as_array().into_iter().flatten()) {
        *slot = item
            .as_f64()
            .filter(|v| v.abs() <= FARTHEST_M)
            .ok_or_else(|| {
                ToolError::invalid(pointer, format!("expected metres within {FARTHEST_M}"))
            })?;
    }
    Ok(WorldPos(DVec3::new(out[0], out[1], out[2])))
}

fn input(value: &Value, pointer: &str) -> Result<VehicleInput, ToolError> {
    serde_json::from_value::<VehicleInput>(value.clone())
        .map(VehicleInput::sanitised)
        .map_err(|err| ToolError::invalid(pointer, err.to_string()))
}

fn position(at: WorldPos) -> Value {
    json!([at.0.x, at.0.y, at.0.z])
}

fn fidelity(args: Args<'_>) -> Option<Fidelity> {
    Some(match args.str("fidelity")? {
        "reduced" => Fidelity::Reduced,
        "kinematic" => Fidelity::Kinematic,
        _ => Fidelity::Full,
    })
}

fn fidelity_name(fidelity: Fidelity) -> &'static str {
    match fidelity {
        Fidelity::Full => "full",
        Fidelity::Reduced => "reduced",
        Fidelity::Kinematic => "kinematic",
    }
}

fn list(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let near = args.get("near").map(|v| triple(v, "/near")).transpose()?;
    let radius = args.f64("radius").unwrap_or(FARTHEST_M);
    let mut found: Vec<(Entity, Vehicle)> = world
        .query::<(Entity, &'static Vehicle)>()
        .iter(world)
        .map(|(entity, vehicle)| (entity, *vehicle))
        .collect();
    found.sort_unstable_by_key(|(entity, _)| entity.to_bits());
    let models = world.resource::<VehicleModels>();
    Ok(found
        .into_iter()
        .filter_map(|(entity, vehicle)| {
            let at = world
                .get::<WorldTransform>(entity)
                .map(|at| (at.position, at.rotation));
            if let Some(near) = near {
                let away = at?.0.relative_to(near).length();
                if f64::from(away) > radius {
                    return None;
                }
            }
            let model = models.and_then(|models| models.get(vehicle.model));
            Some(json!({
                "entity": entity.agent_id(),
                "desc": vehicle.model.to_string(),
                "name": model.map(|model| model.desc().name.clone()),
                "class": model.map(|model| model.desc().class),
                "fidelity": fidelity_name(vehicle.fidelity),
                "position": at.map(|at| position(at.0)),
                "rotation": at.map(|(_, q)| [q.x, q.y, q.z, q.w]),
                "speed_mps": world
                    .get::<Velocity>(entity)
                    .map(|velocity| velocity.linear.length()),
                "held_ticks": world.get::<HeldInput>(entity).map_or(0, |held| held.left)
            }))
        })
        .collect())
}

fn spawn(world: &mut World, tick_hz: u32, args: Args<'_>) -> Result<Value, ToolError> {
    // All that can be refused is, before the session gets anything.
    let named = Named::read(args.required_str("desc")?, "/desc")?;
    let at = args
        .get("at")
        .map(|at| triple(at, "/at"))
        .transpose()?
        .unwrap_or(WorldPos::ORIGIN);
    if let Named::Loaded(id) = &named {
        let models = world.resource::<VehicleModels>();
        if models.and_then(|models| models.get(*id)).is_none() {
            return Err(unknown_model(*id));
        }
    }
    install(world, tick_hz)?;
    let model = load(world, named)?;
    let rotation = Quat::from_axis_angle(Vec3::Y, -number(args, "heading_deg", 0.0).to_radians());
    let spawn = VehicleSpawn {
        rotation,
        velocity: Velocity {
            linear: rotation.rotate(-Vec3::Z) * number(args, "speed_mps", 0.0),
            angular: Vec3::ZERO,
        },
        fidelity: fidelity(args).unwrap_or_default(),
        ..VehicleSpawn::at(model, at)
    };
    let entity = spawn_vehicle(world, &spawn).map_err(failed)?;
    let ride = model_of(
        world,
        Vehicle {
            model,
            fidelity: spawn.fidelity,
        },
    )?
    .stance()
    .ride();
    Ok(json!({
        "entity": entity.agent_id(),
        "desc": model.to_string(),
        "ride_height_m": ride.height_m
    }))
}

fn set_input(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let (entity, _) = vehicle(world, args)?;
    not_external(world, entity)?;
    let input = input(args.get("input").unwrap_or(&json!({})), "/input")?;
    let ticks = args.required_u64("ticks")?.min(MOST_HELD_TICKS) as u32;
    if !world.system_names().any(|name| name == HOLD) {
        world.register_reflected::<HeldInput>("euc_vehicles::HeldInput");
        let mut held = Vec::new();
        world.add_system_before(
            LOD,
            SystemDesc {
                name: HOLD,
                reads: &[],
                writes: &[],
            },
            move |world| hold(world, &mut held),
        );
    }
    world
        .insert(entity, HeldInput { input, left: ticks })
        .map_err(failed)?;
    Recorder::follow(world, entity);
    Ok(json!({ "entity": entity.agent_id(), "ticks": ticks }))
}

fn telemetry(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let (entity, _) = vehicle(world, args)?;
    let now = world
        .get::<VehicleTelemetry>(entity)
        .map(serde_json::to_value)
        .transpose()
        .map_err(failed)?;
    Recorder::follow(world, entity);
    let mut out = json!({ "entity": entity.agent_id(), "now": now });
    let Some(ticks) = args.u64("ticks") else {
        return Ok(out);
    };
    let track = world
        .resource::<Recorder>()
        .and_then(|recorder| recorder.tracks.last())
        .map(|(_, track)| track);
    let track = track.into_iter().flatten();
    let kept = track.clone().count();
    let wheels = args.bool("wheels").unwrap_or(false);
    let rows = track
        .skip(kept.saturating_sub(usize::try_from(ticks).unwrap_or(MOST_RECORDED)))
        .map(|row| {
            let mut row = serde_json::to_value(row)?;
            if let (false, Some(row)) = (wheels, row.as_object_mut()) {
                row.remove("wheels");
                row.remove("count");
            }
            Ok(row)
        })
        .collect::<Result<Vec<Value>, serde_json::Error>>()
        .map_err(failed)?;
    out["recorded"] = kept.into();
    out["ticks"] = rows.into();
    Ok(out)
}

fn predict(world: &World, args: Args<'_>) -> Result<Value, ToolError> {
    let (entity, _) = vehicle(world, args)?;
    let inputs = args
        .get("inputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(at, value)| input(value, &format!("/inputs/{at}")))
        .collect::<Result<Vec<_>, _>>()?;
    let ticks = args.u64("ticks_per_input").unwrap_or(1) as u32;
    let mut path = Vec::with_capacity(inputs.len());
    if !predict_vehicle(world, entity, &inputs, ticks, &mut path) {
        return Err(ToolError::not_found(
            format!("a step to predict `{}` with", entity.agent_id()),
            "The vehicle is kinematic, held or a client's, or has not had its first tick yet: call session_step once.",
        ));
    }
    let path: Vec<Value> = path
        .iter()
        .map(|pose| {
            let q = pose.rotation;
            json!({ "position": position(pose.position), "rotation": [q.x, q.y, q.z, q.w] })
        })
        .collect();
    Ok(json!({ "entity": entity.agent_id(), "ticks_per_input": ticks, "path": path }))
}

fn capabilities_of(world: &World, args: Args<'_>) -> Result<Value, ToolError> {
    let (entity, vehicle) = vehicle(world, args)?;
    model_of(world, vehicle)?;
    let can = vehicle_capabilities(world, entity)
        .ok_or_else(|| ToolError::failed("the session has lost its vehicle settings"))?;
    let mut out = serde_json::to_value(can).map_err(failed)?;
    out["entity"] = entity.agent_id().into();
    Ok(out)
}

fn set_fidelity(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let (entity, _) = vehicle(world, args)?;
    not_external(world, entity)?;
    let to = fidelity(args).unwrap_or_default();
    // Left to its distance it would change back on the next tick.
    let had_lod = world.get::<VehicleLod>(entity).is_some();
    if had_lod {
        world.remove::<VehicleLod>(entity).map_err(failed)?;
    }
    if let Some(vehicle) = world.get_mut::<Vehicle>(entity) {
        vehicle.fidelity = to;
    }
    Ok(json!({
        "entity": entity.agent_id(),
        "fidelity": fidelity_name(to),
        "took_off_distance_lod": had_lod
    }))
}

fn damage(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let (entity, vehicle) = vehicle(world, args)?;
    let name = args.required_str("component")?;
    let at = args.get("at").map(|at| triple(at, "/at")).transpose()?;
    let model = model_of(world, vehicle)?;
    let component = model.damage_component(name).ok_or_else(|| {
        let components = &model.desc().damage.components;
        let names: Vec<&str> = components.iter().map(|c| c.name.as_str()).collect();
        ToolError::not_found(
            format!("damage component `{name}`"),
            if names.is_empty() {
                "The vehicle's description names none.".to_string()
            } else {
                format!("The vehicle's components: {}.", names.join(", "))
            },
        )
    })?;
    let most = model.desc().damage.components[usize::from(component.0)].max_health;
    let left = damage_vehicle(world, entity, component, number(args, "amount", 0.0), at).map_err(
        |err| match err {
            VehicleError::NoDamage(_) => ToolError::not_found(
                format!("the damage of `{}`", entity.agent_id()),
                "A vehicle has its health from its first tick: call session_step once.",
            ),
            err => failed(err),
        },
    )?;
    let phase = world.get::<VehicleDamage>(entity).map(VehicleDamage::phase);
    Ok(json!({
        "entity": entity.agent_id(),
        "component": name,
        "health": left,
        "max_health": most,
        "phase": phase
    }))
}

fn tune(world: &mut World, args: Args<'_>) -> Result<Value, ToolError> {
    let (_, vehicle) = vehicle(world, args)?;
    let old = model_of(world, vehicle)?;
    let patch = args.get("patch").unwrap_or(&Value::Null);
    if !patch.is_object() {
        return Err(ToolError::invalid("/patch", "expected an object"));
    }
    let (new, inverse) = tuned(old, patch)?;
    let resets = new.damage_layout() != old.damage_layout();
    let count = world
        .query::<&'static Vehicle>()
        .iter(world)
        .filter(|v| v.model == vehicle.model)
        .count();
    if let Some(models) = world.resource_mut::<VehicleModels>() {
        models.insert(vehicle.model, new);
    }
    Ok(json!({
        "desc": vehicle.model.to_string(),
        "vehicles": count,
        "damage_reset": resets,
        "inverse": inverse
    }))
}

/// A metric that never came about is null.
fn metrics_json<'a>(metrics: impl Iterator<Item = (&'a str, f32)>) -> Value {
    let fields = metrics.map(|(name, value)| {
        let value = if value.is_finite() {
            // The digits that a shortest f32 has, not those of an f64 near it.
            let mut text = String::new();
            let _ = write!(text, "{value}");
            text.parse::<f64>().map_or(Value::Null, Value::from)
        } else {
            Value::Null
        };
        (name.to_string(), value)
    });
    Value::Object(fields.collect::<Map<_, _>>())
}

fn run_json(run: &Run) -> Value {
    let row = |p: &crate::manoeuvre::Point| {
        metrics_json(
            [
                ("t_s", p.t_s),
                ("right_m", p.right_m),
                ("ahead_m", p.ahead_m),
                ("heading_deg", p.heading_deg),
                ("speed_kmh", p.speed_kmh),
                ("along_g", p.along_g),
                ("across_g", p.across_g),
            ]
            .into_iter(),
        )
    };
    json!({
        "metrics": metrics_json(run.metrics.iter().copied()),
        "rolled_over": run.rolled_over,
        "trajectory": run.trajectory.iter().map(row).collect::<Vec<_>>()
    })
}

impl VehiclesSurface {
    /// The vehicle that `key` names, ready to drive. A loaded model's is looked up in `/session`.
    fn drivable(&self, args: Args<'_>, key: &str) -> Result<Drivable, ToolError> {
        let pointer = format!("/{key}");
        let desc = match Named::read(args.required_str(key)?, &pointer)? {
            Named::Written(desc) => *desc,
            Named::Loaded(id) => {
                let session = args.str("session").ok_or_else(|| {
                    ToolError::invalid("/session", "a model's asset id needs the session it is in")
                })?;
                self.sessions.with_session(session, |session| {
                    let world = session.get::<World>();
                    let models = world.and_then(|world| world.resource::<VehicleModels>());
                    let model = models
                        .and_then(|models| models.get(id))
                        .ok_or_else(|| unknown_model(id))?;
                    let mut desc = VehicleDesc::clone(model.desc());
                    // No chassis touches anything here, so its box does.
                    desc.chassis.collider = None;
                    Ok(desc)
                })?
            }
        };
        Drivable::new(desc).map_err(|err| ToolError::invalid(pointer, err.to_string()))
    }

    fn run_manoeuvre(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let key = args.required_str("manoeuvre")?;
        let manoeuvre = Manoeuvre::from_key(key)
            .ok_or_else(|| ToolError::invalid("/manoeuvre", "no such manoeuvre"))?;
        let vehicle = self.drivable(args, "desc")?;
        let other = match args.str("compare_to") {
            Some(_) => Some(self.drivable(args, "compare_to")?),
            None => None,
        };
        for (vehicle, pointer) in [(Some(&vehicle), "/desc"), (other.as_ref(), "/compare_to")] {
            if manoeuvre == Manoeuvre::Launch && vehicle.is_some_and(|v| !v.has_engine()) {
                return Err(ToolError::invalid(
                    pointer,
                    "it has no engine to launch with",
                ));
            }
        }
        // Both are driven the same.
        let course = Course::suited(
            manoeuvre,
            number(args, "grip", 1.0),
            args.f64("speed_kmh").map(|v| v as f32 / 3.6),
            args.f64("radius_m").map(|v| v as f32),
            &vehicle,
        );
        let run_of = run(&vehicle, &course);
        let mut out = run_json(&run_of);
        out["manoeuvre"] = key.into();
        if let Some(other) = other {
            let other = run(&other, &course);
            out["difference"] = metrics_json(
                run_of
                    .metrics
                    .iter()
                    .zip(&other.metrics)
                    .map(|(is, was)| (is.0, is.1 - was.1)),
            );
            out["compared"] = run_json(&other);
        }
        Ok(out)
    }
}

fn metres() -> Value {
    json!({ "type": "array", "items": { "type": "number", "minimum": -FARTHEST_M, "maximum": FARTHEST_M }, "minItems": 3, "maxItems": 3 })
}

fn desc_arg(text: &str) -> Value {
    let names: Vec<&str> = examples::ALL.iter().map(|(name, _)| *name).collect();
    json!({
        "type": "string",
        "minLength": 1,
        "maxLength": MOST_DESC_BYTES,
        "description": format!("{text} An example ({}), the asset id of a model the session has loaded, or a whole description in RON.", names.join(", "))
    })
}

fn input_schema() -> Value {
    let unit = || json!({ "type": "number", "minimum": 0, "maximum": 1 });
    let signed = || json!({ "type": "number", "minimum": -1, "maximum": 1 });
    let switch = || json!({ "type": "boolean" });
    json!({
        "type": "object",
        "description": "What the driver does. What is left out is not touched. `steer` is positive to the right; `gear_request` is None, Up, Down or {\"Set\": n}, and counts in the first tick only.",
        "properties": {
            "throttle": unit(),
            "brake": unit(),
            "steer": signed(),
            "handbrake": switch(),
            "clutch": unit(),
            "gear_request": {},
            "collective": signed(),
            "pitch": signed(),
            "roll": signed(),
            "yaw": signed(),
            "assists_override": {
                "type": "object",
                "description": "Replaces the description's switches; one left out is off. Without balance nobody holds a two-wheeler.",
                "properties": { "abs": switch(), "tcs": switch(), "esc": switch(), "steering": switch(), "countersteer": switch(), "balance": switch() },
                "additionalProperties": false
            }
        },
        "additionalProperties": false
    })
}

/// The schema of a tool on one vehicle of a session, with `more` properties, `needed` ones among
/// them.
fn on_vehicle(more: Value, needed: &[&str]) -> Value {
    let mut properties = Map::new();
    properties.insert("session".into(), session_arg());
    properties.insert(
        "entity".into(),
        json!({ "type": "string", "description": "A vehicle such as `3v1`, from vehicles_list." }),
    );
    if let Value::Object(more) = more {
        properties.extend(more);
    }
    let required: Vec<&str> = ["session", "entity"]
        .iter()
        .chain(needed)
        .copied()
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

const FIDELITIES: [&str; 3] = ["full", "reduced", "kinematic"];

impl AgentSurface for VehiclesSurface {
    fn namespace(&self) -> &'static str {
        "vehicles"
    }

    fn summary(&self) -> &'static str {
        "Each headless session's vehicles: spawn, drive, tune and damage them, read their telemetry, predict their path, and run standard manoeuvres on a description."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "vehicles_list",
                "List vehicles",
                "The session's vehicles in entity order: model, class, fidelity, place, speed in m/s, and for how many ticks more an input is held on each. With `near` and `radius`, those within so many metres.",
                Permission::WorldRead,
            )
            .example("Every vehicle", json!({ "session": "s1" }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "near": metres(),
                    "radius": { "type": "number", "minimum": 0, "maximum": FARTHEST_M }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vehicles_spawn",
                "Spawn a vehicle",
                "Spawns a vehicle, with physics and vehicles where the session has none yet. `at` is where the origin of its chassis is: on its wheels at rest it stands `ride_height_m`, which the answer gives, over level ground. It needs ground: physics_spawn_test_body makes some. The vehicle has its body, wheels and health after the next tick.",
                Permission::WorldWrite,
            )
            .output(json!({ "type": "object", "properties": { "entity": { "type": "string" }, "desc": { "type": "string" }, "ride_height_m": { "type": "number" } }, "required": ["entity", "desc", "ride_height_m"] }))
            .example("The example car at 20 m/s", json!({ "session": "s1", "desc": "car", "at": [0.0, 0.6, 0.0], "speed_mps": 20.0 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "desc": desc_arg("What to spawn."),
                    "at": metres(),
                    "heading_deg": { "type": "number", "minimum": -360, "maximum": 360, "description": "How far it is turned to the right of -Z." },
                    "speed_mps": { "type": "number", "minimum": -150, "maximum": 150 },
                    "fidelity": { "enum": FIDELITIES }
                },
                "required": ["session", "desc", "at"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vehicles_set_input",
                "Drive a vehicle",
                "Holds an input on a vehicle for the next `ticks` ticks, over what else writes its input, and then a neutral one for a tick. Another call replaces it. Step the session to drive; from here on the ticks are recorded for vehicles_telemetry.",
                Permission::WorldWrite,
            )
            .example("Half throttle and a little to the right for a second", json!({ "session": "s1", "entity": "0v1", "input": { "throttle": 0.5, "steer": 0.1 }, "ticks": 60 }))
            .input(on_vehicle(
                json!({
                    "input": input_schema(),
                    "ticks": { "type": "integer", "minimum": 1, "maximum": MOST_HELD_TICKS }
                }),
                &["input", "ticks"],
            )),
            ToolDesc::new(
                "vehicles_telemetry",
                "Read a vehicle's telemetry",
                "What a vehicle does `now`: speed, engine, gear, damage and each wheel's load, slip and contact. With `ticks`, also the last so many ticks, oldest first, without wheels unless `wheels` is true. Ticks are recorded from the first vehicles_set_input or vehicles_telemetry that names the vehicle, at most 600, for the 8 vehicles named last; restoring a snapshot does not take them back.",
                Permission::WorldRead,
            )
            .example("Now and the last second", json!({ "session": "s1", "entity": "0v1", "ticks": 60 }))
            .input(on_vehicle(
                json!({
                    "ticks": { "type": "integer", "minimum": 1, "maximum": MOST_RECORDED },
                    "wheels": { "type": "boolean" }
                }),
                &[],
            )),
            ToolDesc::new(
                "vehicles_capabilities",
                "What a vehicle can do",
                "Top speed, greatest acceleration, braking and cornering, and tightest circle of a vehicle, as damaged as it is and on the ground it stands on. Worked out from its description, within about a tenth of what it does; with a burst tyre on a driven wheel, `max_accel_mps2` is up to a quarter too high.",
                Permission::WorldRead,
            )
            .example("For a driver's plan", json!({ "session": "s1", "entity": "0v1" }))
            .input(on_vehicle(json!({}), &[])),
            ToolDesc::new(
                "vehicles_predict_path",
                "Predict a vehicle's path",
                "Where a vehicle would be after each of these inputs, with nothing in the session changed. Within about a metre after two seconds. Collisions and other vehicles are not predicted.",
                Permission::WorldRead,
            )
            .example("Two ticks of full brake", json!({ "session": "s1", "entity": "0v1", "inputs": [{ "brake": 1.0 }], "ticks_per_input": 2 }))
            .input(on_vehicle(
                json!({
                    "inputs": { "type": "array", "items": input_schema(), "minItems": 1, "maxItems": MOST_INPUTS },
                    "ticks_per_input": { "type": "integer", "minimum": 1, "maximum": 2 }
                }),
                &["inputs"],
            )),
            ToolDesc::new(
                "vehicles_set_fidelity",
                "Set a vehicle's fidelity",
                "Runs a vehicle at full or reduced fidelity, or kinematic: without a body. One whose fidelity went by its distance no longer does, and the answer says so.",
                Permission::WorldWrite,
            )
            .example("The cheaper step", json!({ "session": "s1", "entity": "0v1", "fidelity": "reduced" }))
            .input(on_vehicle(
                json!({ "fidelity": { "enum": FIDELITIES } }),
                &["fidelity"],
            )),
            ToolDesc::new(
                "vehicles_damage",
                "Damage a vehicle",
                "Takes `amount` of health off one component of a vehicle, by the name its description gives it, and says how much is left. `at` is where it is struck: damaged steering pulls to that side.",
                Permission::WorldWrite,
            )
            .example("A hit to the engine", json!({ "session": "s1", "entity": "0v1", "component": "engine", "amount": 40.0 }))
            .input(on_vehicle(
                json!({
                    "component": { "type": "string" },
                    "amount": { "type": "number", "minimum": 0, "maximum": 1.0e9 },
                    "at": metres()
                }),
                &["component", "amount"],
            )),
            ToolDesc::new(
                "vehicles_tune",
                "Tune a vehicle's model",
                "Changes the description of a vehicle's model with a JSON merge patch that may also reach into a list by number, as in {\"axles\": {\"0\": {\"brake_torque_nm\": 2000}}}. Every vehicle of the model takes it on the next tick, and `vehicles` says how many. A patch that leaves the description invalid changes nothing. `inverse` is the patch that undoes it; snapshots do not hold models. `damage_reset` says that the damage components changed, which makes the vehicles whole.",
                Permission::WorldWrite,
            )
            .output(json!({ "type": "object", "properties": { "desc": { "type": "string" }, "vehicles": { "type": "integer" }, "damage_reset": { "type": "boolean" }, "inverse": { "type": "object" } }, "required": ["desc", "vehicles", "damage_reset", "inverse"] }))
            .example("A lighter chassis", json!({ "session": "s1", "entity": "0v1", "patch": { "chassis": { "mass_kg": 1200.0 } } }))
            .input(on_vehicle(json!({ "patch": { "type": "object" } }), &["patch"])),
            ToolDesc::new(
                "vehicles_run_manoeuvre",
                "Run a manoeuvre",
                "Drives a description through a standard manoeuvre in a world of its own, on level ground, with the driver of the engine's handling tests, and gives its metrics and at most 200 points of its way. A drive ends early once the vehicle lies on its side, has been off the ground for a second or is 3.7 km away; a metric is null where it never came about or means nothing, as the understeer of a two-wheeler. With `compare_to`, a second description is driven the same, and `difference` is each metric's change from it. Speed and circle are chosen to suit `desc` unless given. No session is touched; `session` is needed only to name a model that one has loaded, such as one that vehicles_tune changed.",
                Permission::SessionManage,
            )
            .output(json!({ "type": "object", "properties": { "manoeuvre": { "type": "string" }, "metrics": { "type": "object" }, "rolled_over": { "type": "boolean" }, "trajectory": { "type": "array" }, "difference": { "type": "object" }, "compared": { "type": "object" } }, "required": ["manoeuvre", "metrics", "rolled_over", "trajectory"] }))
            .example("How the example car stops in the wet", json!({ "desc": "car", "manoeuvre": "brake_100_0", "grip": 0.7 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "desc": desc_arg("What to drive."),
                    "manoeuvre": { "enum": Manoeuvre::ALL.map(Manoeuvre::key) },
                    "grip": { "type": "number", "minimum": 0.05, "maximum": 2, "description": "The ground's; 1 is a dry road." },
                    "speed_kmh": { "type": "number", "minimum": 5, "maximum": 200, "description": "Of brake_100_0, step_steer and slalom." },
                    "radius_m": { "type": "number", "minimum": 4, "maximum": 200, "description": "Of skidpad and circle." },
                    "compare_to": desc_arg("What to compare it with."),
                    "session": session_arg()
                },
                "required": ["desc", "manoeuvre"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "vehicles_invariants",
                "Read the module's invariants",
                "What holds of the vehicles module whatever is changed in it.",
                Permission::WorldRead,
            )
            .example("Before a change to the module", json!({}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "vehicles_run_manoeuvre" => return self.run_manoeuvre(args).map(Into::into),
            "vehicles_invariants" => return Ok(json!({ "invariants": INVARIANTS }).into()),
            _ => {}
        }
        let id = args.required_str("session")?;
        let value = self.sessions.with_session(id, |session| {
            let tick_hz = session.tick_rate();
            let world = session
                .require_mut::<World>("the world", "The host gives every session a world.")?;
            match tool {
                "vehicles_list" => list(world, args).map(|v| json!({ "vehicles": v })),
                "vehicles_spawn" => spawn(world, tick_hz, args),
                "vehicles_set_input" => set_input(world, args),
                "vehicles_telemetry" => telemetry(world, args),
                "vehicles_capabilities" => capabilities_of(world, args),
                "vehicles_predict_path" => predict(world, args),
                "vehicles_set_fidelity" => set_fidelity(world, args),
                "vehicles_damage" => damage(world, args),
                "vehicles_tune" => tune(world, args),
                _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
            }
        })?;
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use euc_asset_db::AssetId;

    use super::*;

    /// A chassis that a game has cooked a shape for keeps it, and its layer, whatever is tuned.
    #[test]
    fn a_loaded_collider_outlasts_a_patch() {
        let mut desc = examples::car().unwrap();
        desc.chassis.collider = Some(AssetId(7));
        let shape = euc_physics::ShapeRef::Capsule {
            radius: 0.7,
            half_height: 1.4,
        };
        let mut collider = Collider::new(shape);
        collider.user_tag = 123;
        let old = VehicleModel::with_collider(desc, collider.clone()).unwrap();
        let patch = json!({ "chassis": { "half_extents_m": [1.0, 0.5, 2.0], "mass_kg": 900.0 } });
        let (new, inverse) = tuned(&old, &patch).unwrap();
        assert_eq!(new.desc().chassis.mass_kg, 900.0);
        assert_eq!(new.collider(), old.collider());
        let (back, _) = tuned(&new, &inverse).unwrap();
        assert_eq!((back.desc(), back.collider()), (old.desc(), old.collider()));
        for other in [json!(null), json!("00000000000000000000000000000008")] {
            assert!(tuned(&old, &json!({ "chassis": { "collider": other } })).is_err());
        }
    }
}
