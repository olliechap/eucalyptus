//! `session_*` and `ecs_*`: throwaway headless worlds that agents step, query and snapshot.
//!
//! A session is an in-process [`World`] that starts paused at tick 0 and advances only when an
//! agent steps it (EMCP-D6). It never touches the project. Its component types and systems come
//! from a [`Sessions`] setup: [`Sessions::sandbox`] has `Name`, `Transform` and `Velocity` with a
//! `motion` system, until games register their own.
//!
//! [`SessionStore`] is the host's [`SessionAccess`] (MCP-15): a module's own surface gets the
//! [`SharedSessions`] as an `Arc<dyn SessionAccess>` and reaches a session's world, kernel and its
//! own per-session parts through [`SessionMut`], without depending on this crate.

use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_agent_surface::session::{SessionAccess, SessionMut};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Component, Entity, Resource, SystemDesc, World, WorldDesc};
use euc_reflect::{Reflect, TypeInfo, TypeKind, Value as RValue};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use euc_kernel::SessionKernel;

/// Session ticks per second. One `session_step` tick is 1/60 s of simulated time.
pub const TICK_HZ: u32 = 60;
const MAX_SESSIONS: usize = 8;
const MAX_ENTITIES: usize = 10_000;
pub(crate) use euc_agent_surface::session::{session_arg, MAX_STEP};
const MAX_SNAPSHOTS: usize = 16;

/// A component type agents read and write by name, as JSON.
#[derive(Clone)]
pub struct ComponentType {
    pub name: &'static str,
    /// JSON Schema of the component's JSON form.
    pub schema: Value,
    register: fn(&mut World, &'static str),
    insert: fn(&mut World, Entity, Value) -> Result<(), String>,
    get: fn(&World, Entity) -> Option<Value>,
}

impl ComponentType {
    /// `T` round-trips through serde, which gives both its JSON form and its snapshot form.
    pub fn of<T>(name: &'static str, schema: Value) -> Self
    where
        T: Component + Serialize + DeserializeOwned + Clone,
    {
        Self {
            name,
            schema,
            register: register::<T>,
            insert: insert::<T>,
            get: get::<T>,
        }
    }
}

impl ComponentType {
    /// `T` derives `Reflect`: the world reads and writes it as a reflected value under its type
    /// name (ECS-07), and agents see that value as JSON.
    pub fn reflect<T: Component + Reflect>() -> Self {
        let info = T::type_info();
        Self {
            name: info.name,
            schema: info.json_schema(),
            register: |world, _| world.register_reflect::<T>(),
            insert: insert_reflect::<T>,
            get: |world, entity| {
                world
                    .get_value(entity, T::type_info().name)
                    .map(|value| euc_reflect::patch::to_json(&value))
            },
        }
    }
}

fn insert_reflect<T: Component + Reflect>(
    world: &mut World,
    entity: Entity,
    json: Value,
) -> Result<(), String> {
    let info = T::type_info();
    // The current value gives every number its width; a new component falls back to the
    // field types the type info names.
    let like = world
        .get_value(entity, info.name)
        .or_else(|| template(info));
    let value = from_json(&json, like.as_ref())?;
    world
        .set_value(entity, info.name, &value)
        .map_err(|err| err.to_string())
}

/// A value of `info`'s shape where its fields are primitives, to read JSON numbers by.
fn template(info: &TypeInfo) -> Option<RValue> {
    if info.kind != TypeKind::Struct {
        return primitive(info.name);
    }
    let fields = info
        .fields
        .iter()
        .map(|field| {
            (
                field.name.to_string(),
                primitive(field.type_name).unwrap_or(RValue::Unit),
            )
        })
        .collect();
    Some(RValue::Struct {
        name: info.name.to_string(),
        fields,
    })
}

fn primitive(type_name: &str) -> Option<RValue> {
    Some(match type_name {
        "bool" => RValue::Bool(false),
        "i32" => RValue::I32(0),
        "f32" => RValue::F32(0.0),
        "f64" => RValue::F64(0.0),
        "i64" | "u8" | "u16" | "u32" => RValue::I64(0),
        "String" => RValue::Str(String::new()),
        _ => return None,
    })
}

/// JSON as a reflected value, shaped like `like` where it is given: its numbers take `like`'s
/// widths and its structs `like`'s name and field order. Unknown fields are refused.
fn from_json(json: &Value, like: Option<&RValue>) -> Result<RValue, String> {
    let like = like.filter(|like| !matches!(like, RValue::Unit));
    Ok(match (json, like) {
        (Value::Null, _) => RValue::Unit,
        (Value::Bool(v), _) => RValue::Bool(*v),
        (Value::Number(n), Some(RValue::F32(_))) => RValue::F32(n.as_f64().unwrap_or(0.0) as f32),
        (Value::Number(n), Some(RValue::F64(_))) => RValue::F64(n.as_f64().unwrap_or(0.0)),
        (Value::Number(n), Some(RValue::I32(_))) => RValue::I32(
            n.as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| format!("{n} is not an i32"))?,
        ),
        (Value::Number(n), Some(RValue::I64(_))) => {
            RValue::I64(n.as_i64().ok_or_else(|| format!("{n} is not an integer"))?)
        }
        (Value::Number(n), _) => match n.as_i64() {
            Some(v) => RValue::I64(v),
            None => RValue::F64(n.as_f64().unwrap_or(0.0)),
        },
        (Value::String(text), _) => RValue::Str(text.clone()),
        (Value::Array(items), like) => {
            let item = match like {
                Some(RValue::List(items)) => items.first(),
                _ => None,
            };
            RValue::List(
                items
                    .iter()
                    .map(|json| from_json(json, item))
                    .collect::<Result<_, _>>()?,
            )
        }
        (Value::Object(map), Some(RValue::Struct { name, fields })) => {
            if let Some(unknown) = map
                .keys()
                .find(|key| !fields.iter().any(|(f, _)| f == *key))
            {
                return Err(format!("{name} has no field {unknown}"));
            }
            let fields = fields
                .iter()
                .map(|(field, like)| {
                    let value = match map.get(field) {
                        Some(json) => from_json(json, Some(like))?,
                        None => like.clone(),
                    };
                    Ok((field.clone(), value))
                })
                .collect::<Result<_, String>>()?;
            RValue::Struct {
                name: name.clone(),
                fields,
            }
        }
        (Value::Object(map), like) if map.contains_key("variant") => {
            let variant = map["variant"]
                .as_str()
                .ok_or("an enum's variant is a string")?
                .to_string();
            let payload_like = match like {
                Some(RValue::Enum {
                    variant: v,
                    payload,
                }) if *v == variant => Some(&**payload),
                _ => None,
            };
            let payload = match map.get("payload") {
                Some(json) => from_json(json, payload_like)?,
                None => RValue::Unit,
            };
            RValue::Enum {
                variant,
                payload: Box::new(payload),
            }
        }
        (Value::Object(map), _) => RValue::Struct {
            name: String::new(),
            fields: map
                .iter()
                .map(|(field, json)| Ok((field.clone(), from_json(json, None)?)))
                .collect::<Result<_, String>>()?,
        },
    })
}

fn register<T: Component + Serialize + DeserializeOwned + Clone>(
    world: &mut World,
    name: &'static str,
) {
    world.register_reflected::<T>(name);
}

fn insert<T: Component + DeserializeOwned>(
    world: &mut World,
    entity: Entity,
    value: Value,
) -> Result<(), String> {
    let component: T = serde_json::from_value(value).map_err(|err| err.to_string())?;
    world
        .insert(entity, component)
        .map_err(|err| err.to_string())
}

fn get<T: Component + Serialize>(world: &World, entity: Entity) -> Option<Value> {
    serde_json::to_value(world.get::<T>(entity)?).ok()
}

/// A display name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Name(pub String);
impl Component for Name {}

/// Position, rotation (a unit quaternion, x y z w) and scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Transform {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}
impl Component for Transform {}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }
}

/// Units per second. The `motion` system adds it to `Transform.translation` every tick.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Velocity {
    pub linear: [f32; 3],
}
impl Component for Velocity {}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn motion(world: &mut World) {
    let dt = 1.0 / world.resource::<TickRate>().map_or(TICK_HZ, |rate| rate.0) as f32;
    for entity in world.entities_with_both::<Transform, Velocity>() {
        let Some(linear) = world
            .get::<Velocity>(entity)
            .map(|velocity| velocity.linear)
        else {
            continue;
        };
        if let Some(transform) = world.get_mut::<Transform>(entity) {
            for (axis, speed) in transform.translation.iter_mut().zip(linear) {
                *axis += speed * dt;
            }
        }
    }
}

fn vector(len: usize) -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": len, "maxItems": len })
}

/// The session's tick rate in hertz, as a world resource, so a system's step is `1 / rate`
/// seconds. `kernel_set_tick_rate` changes it; it starts at [`TICK_HZ`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickRate(pub u32);
impl Resource for TickRate {}

pub(crate) struct Session {
    id: String,
    pub(crate) world: World,
    pub(crate) tick: u64,
    snapshots: Vec<(String, u64, String)>,
    next_snapshot: u32,
    pub(crate) kernel: SessionKernel,
    /// What modules' surfaces keep on this session; dropped with it.
    parts: BTreeMap<TypeId, Box<dyn Any + Send>>,
}

impl Session {
    /// Runs the world's systems for `ticks` fixed ticks, and the kernel's `Tick` phase with them.
    pub(crate) fn step_ticks(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.kernel.app.step_ticks(1);
            self.world.run_schedule();
        }
        self.tick += ticks;
    }
}

/// The open sessions and the setup every new session gets. Shared by the session and ECS
/// surfaces through [`SharedSessions`].
pub struct Sessions {
    components: Vec<ComponentType>,
    systems: Vec<SessionSystem>,
    open: BTreeMap<String, Session>,
    next_id: u32,
}

pub type SharedSessions = Arc<SessionStore>;

/// The open sessions behind their lock: the host's [`SessionAccess`] (MCP-15).
pub struct SessionStore(Mutex<Sessions>);

impl std::ops::Deref for SessionStore {
    type Target = Mutex<Sessions>;

    fn deref(&self) -> &Mutex<Sessions> {
        &self.0
    }
}

/// A system every new session gets: how it is scheduled, and the function it runs each tick.
pub type SessionSystem = (SystemDesc, fn(&mut World));

impl Sessions {
    // Sessions are only ever shared, so `new` hands back the store surfaces hold.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(components: Vec<ComponentType>, systems: Vec<SessionSystem>) -> SharedSessions {
        Arc::new(SessionStore(Mutex::new(Self {
            components,
            systems,
            open: BTreeMap::new(),
            next_id: 1,
        })))
    }

    /// `Name`, `Transform` and `Velocity`, moved by a `motion` system.
    pub fn sandbox() -> SharedSessions {
        Self::new(
            vec![
                ComponentType::of::<Name>("Name", json!({ "type": "string" })),
                ComponentType::of::<Transform>(
                    "Transform",
                    json!({
                        "type": "object",
                        "properties": { "translation": vector(3), "rotation": vector(4), "scale": vector(3) },
                        "additionalProperties": false
                    }),
                ),
                ComponentType::of::<Velocity>(
                    "Velocity",
                    json!({
                        "type": "object",
                        "properties": { "linear": vector(3) },
                        "additionalProperties": false
                    }),
                ),
            ],
            vec![(
                SystemDesc {
                    name: "motion",
                    reads: &["Velocity"],
                    writes: &["Transform"],
                },
                motion as fn(&mut World),
            )],
        )
    }

    fn new_world(&self) -> World {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(TickRate(TICK_HZ));
        for component in &self.components {
            (component.register)(&mut world, component.name);
        }
        for (desc, run) in &self.systems {
            world.add_system_with(*desc, *run);
        }
        world
    }

    pub(crate) fn session(&mut self, id: &str) -> Result<&mut Session, ToolError> {
        if !self.open.contains_key(id) {
            let open: Vec<&str> = self.open.keys().map(String::as_str).collect();
            let hint = if open.is_empty() {
                "No sessions are open; call session_open.".to_string()
            } else {
                format!("Open sessions: {}.", open.join(", "))
            };
            return Err(ToolError::not_found(format!("session `{id}`"), hint));
        }
        Ok(self.open.get_mut(id).expect("checked above"))
    }

    fn component_names(&self) -> Vec<&'static str> {
        self.components
            .iter()
            .map(|component| component.name)
            .collect()
    }
}

thread_local! {
    /// Set while this thread runs a closure on a session, so a nested call fails, not hangs.
    static IN_SESSION: Cell<bool> = const { Cell::new(false) };
}

impl SessionAccess for SessionStore {
    fn ids(&self) -> Vec<String> {
        self.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .open
            .keys()
            .cloned()
            .collect()
    }

    fn with_session_dyn(
        &self,
        id: &str,
        f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
    ) -> Result<(), ToolError> {
        if IN_SESSION.get() {
            return Err(ToolError::failed(
                "a session tool called with_session inside with_session",
            ));
        }
        let mut sessions = self.lock().unwrap_or_else(PoisonError::into_inner);
        let session = sessions.session(id)?;
        // Cleared on drop, so a closure that panics does not lock this thread out.
        struct Entered;
        impl Drop for Entered {
            fn drop(&mut self) {
                IN_SESSION.set(false);
            }
        }
        IN_SESSION.set(true);
        let _entered = Entered;
        f(session)
    }
}

impl SessionMut for Session {
    fn id(&self) -> &str {
        &self.id
    }

    fn tick(&self) -> u64 {
        self.tick
    }

    fn tick_rate(&self) -> u32 {
        self.kernel.app.clock().tick_rate()
    }

    fn step_ticks(&mut self, ticks: u64) {
        Session::step_ticks(self, ticks);
    }

    fn step_frame(&mut self, frame_dt: f64) -> u64 {
        let before = self.kernel.app.clock().tick().0;
        self.kernel.app.step_frames(1, frame_dt);
        let ticks = self.kernel.app.clock().tick().0 - before;
        for _ in 0..ticks {
            self.world.run_schedule();
        }
        self.tick += ticks;
        ticks
    }

    fn set_tick_rate(&mut self, hz: u32) -> Result<(), ToolError> {
        self.kernel
            .app
            .clock_mut()
            .set_tick_rate(hz)
            .map_err(|err| ToolError::invalid("/hz", err.to_string()))?;
        self.world.insert_resource(TickRate(hz));
        Ok(())
    }

    fn state_hash(&self) -> Result<String, ToolError> {
        state_hash(&self.world)
    }

    fn part(&self, ty: TypeId) -> Option<&dyn Any> {
        if ty == TypeId::of::<World>() {
            return Some(&self.world);
        }
        if ty == TypeId::of::<SessionKernel>() {
            return Some(&self.kernel);
        }
        self.parts.get(&ty).map(|part| &**part as &dyn Any)
    }

    fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any> {
        if ty == TypeId::of::<World>() {
            return Some(&mut self.world);
        }
        if ty == TypeId::of::<SessionKernel>() {
            return Some(&mut self.kernel);
        }
        self.parts
            .get_mut(&ty)
            .map(|part| &mut **part as &mut dyn Any)
    }

    fn insert_part(&mut self, part: Box<dyn Any + Send>) {
        let ty = (*part).type_id();
        if ty != TypeId::of::<World>() {
            self.parts.insert(ty, part);
        }
    }
}

pub(crate) fn lock(sessions: &SharedSessions) -> MutexGuard<'_, Sessions> {
    sessions.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `"3v1"`: index 3, generation 1.
pub(crate) fn entity_id(entity: Entity) -> String {
    entity.agent_id()
}

pub(crate) fn parse_entity(world: &World, id: &str) -> Result<Entity, ToolError> {
    let entity = Entity::from_agent_id(id)
        .ok_or_else(|| ToolError::invalid("/entity", "expected an entity id such as `0v1`"))?;
    if !world.is_alive(entity) {
        return Err(ToolError::not_found(
            format!("entity `{id}`"),
            "It was despawned, or belongs to another session. Call ecs_query to list entities.",
        ));
    }
    Ok(entity)
}

/// FNV-1a over the world's RON snapshot. Equal hashes mean equal component state.
pub(crate) fn state_hash(world: &World) -> Result<String, ToolError> {
    let text = world
        .snapshot_ron()
        .map_err(|err| ToolError::failed(err.to_string()))?;
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    Ok(format!("{hash:016x}"))
}

/// Opens, steps, snapshots and closes sessions.
pub struct SessionSurface(pub SharedSessions);

impl AgentSurface for SessionSurface {
    fn namespace(&self) -> &'static str {
        "session"
    }

    fn summary(&self) -> &'static str {
        "Throwaway headless worlds: open one, step it tick by tick, snapshot and restore it. Nothing touches the project."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let only_session = json!({
            "type": "object",
            "properties": { "session": session_arg() },
            "required": ["session"],
            "additionalProperties": false
        });
        vec![
            ToolDesc::new(
                "session_open",
                "Open a session",
                "Opens a headless world, paused at tick 0, with the sandbox components and systems. Returns its id. Up to 8 sessions stay open at once.",
                Permission::SessionManage,
            ),
            ToolDesc::new(
                "session_step",
                "Step a session",
                "Runs the session's systems for a number of ticks (60 per simulated second). Returns the tick, the live entity count, and a state hash: equal hashes mean equal state.",
                Permission::SessionManage,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "ticks": { "type": "integer", "minimum": 1, "maximum": MAX_STEP, "default": 1 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "session_snapshot",
                "Snapshot a session",
                "Saves the session's state in memory and returns a snapshot id for session_restore.",
                Permission::SessionManage,
            )
            .input(only_session.clone()),
            ToolDesc::new(
                "session_restore",
                "Restore a snapshot",
                "Puts the session back to a snapshot: entities, components and tick.",
                Permission::SessionManage,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "snapshot": { "type": "string", "description": "A snapshot id from session_snapshot." }
                },
                "required": ["session", "snapshot"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "session_close",
                "Close a session",
                "Closes a session and frees its world and snapshots.",
                Permission::SessionManage,
            )
            .input(only_session),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut sessions = lock(&self.0);
        let value = match tool {
            "session_open" => {
                if sessions.open.len() >= MAX_SESSIONS {
                    return Err(ToolError::failed(format!(
                        "{MAX_SESSIONS} sessions are open; close one with session_close"
                    )));
                }
                let id = format!("s{}", sessions.next_id);
                sessions.next_id += 1;
                let mut world = sessions.new_world();
                let kernel = SessionKernel::headless(TICK_HZ)
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                world.set_job_system(Arc::clone(&kernel.jobs));
                let systems: Vec<&str> = world.system_names().collect();
                let out = json!({
                    "session": id,
                    "tick": 0,
                    "tick_hz": TICK_HZ,
                    "components": sessions.component_names(),
                    "systems": systems
                });
                sessions.open.insert(
                    id.clone(),
                    Session {
                        id,
                        world,
                        tick: 0,
                        snapshots: Vec::new(),
                        next_snapshot: 1,
                        kernel,
                        parts: BTreeMap::new(),
                    },
                );
                out
            }
            "session_step" => {
                let id = args.required_str("session")?;
                let ticks = args.u64("ticks").unwrap_or(1);
                let session = sessions.session(id)?;
                session.step_ticks(ticks);
                json!({
                    "session": id,
                    "tick": session.tick,
                    "alive": session.world.alive_count(),
                    "hash": state_hash(&session.world)?
                })
            }
            "session_snapshot" => {
                let id = args.required_str("session")?;
                let session = sessions.session(id)?;
                let text = session
                    .world
                    .snapshot_ron()
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                let snapshot = format!("{id}.{}", session.next_snapshot);
                session.next_snapshot += 1;
                if session.snapshots.len() >= MAX_SNAPSHOTS {
                    session.snapshots.remove(0);
                }
                let bytes = text.len();
                session
                    .snapshots
                    .push((snapshot.clone(), session.tick, text));
                json!({ "session": id, "snapshot": snapshot, "tick": session.tick, "bytes": bytes })
            }
            "session_restore" => {
                let id = args.required_str("session")?;
                let wanted = args.required_str("snapshot")?;
                let session = sessions.session(id)?;
                let Some((_, tick, text)) = session
                    .snapshots
                    .iter()
                    .find(|(name, ..)| name == wanted)
                    .cloned()
                else {
                    let kept: Vec<&str> = session
                        .snapshots
                        .iter()
                        .map(|(name, ..)| name.as_str())
                        .collect();
                    return Err(ToolError::not_found(
                        format!("snapshot `{wanted}`"),
                        format!(
                            "Snapshots of {id}: {}. Only the last {MAX_SNAPSHOTS} are kept.",
                            kept.join(", ")
                        ),
                    ));
                };
                session
                    .world
                    .restore_ron(&text)
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                session.tick = tick;
                json!({
                    "session": id,
                    "tick": tick,
                    "alive": session.world.alive_count(),
                    "hash": state_hash(&session.world)?
                })
            }
            "session_close" => {
                let id = args.required_str("session")?;
                sessions.session(id)?;
                sessions.open.remove(id);
                let open: Vec<&String> = sessions.open.keys().collect();
                json!({ "closed": id, "open": open })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

/// Spawns, edits, queries and despawns entities in a session's world.
pub struct EcsSurface(pub SharedSessions);

impl AgentSurface for EcsSurface {
    fn namespace(&self) -> &'static str {
        "ecs"
    }

    fn summary(&self) -> &'static str {
        "Entities and components inside a session's world, and its system schedule."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let sessions = lock(&self.0);
        let names = sessions.component_names();
        let mut by_name = serde_json::Map::new();
        for component in &sessions.components {
            by_name.insert(component.name.to_string(), component.schema.clone());
        }
        let entity = json!({ "type": "string", "description": "An entity id such as `0v1`." });
        vec![
            ToolDesc::new(
                "ecs_spawn",
                "Spawn an entity",
                "Spawns an entity in a session, with optional components given by name. Returns its id.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "components": {
                        "type": "object",
                        "properties": by_name,
                        "additionalProperties": false,
                        "description": "Component values by name, such as {\"Name\": \"crate\", \"Transform\": {\"translation\": [0, 1, 0]}}."
                    }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ecs_set",
                "Set a component",
                "Adds a component to an entity or replaces its value.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "entity": entity,
                    "component": { "enum": names },
                    "value": { "description": "The component's JSON value; see the schemas on ecs_spawn." }
                },
                "required": ["session", "entity", "component", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ecs_despawn",
                "Despawn an entity",
                "Removes an entity and its components (and its children) from a session.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "entity": entity },
                "required": ["session", "entity"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ecs_query",
                "Query entities",
                "Lists live entities with their component values, optionally only those that have every listed component.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "with": { "type": "array", "items": { "enum": names } },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ecs_schedule",
                "Show the schedule",
                "Returns the session's tick systems with what each reads and writes, the conflict-free waves they run in, and the pairs that conflict.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg() },
                "required": ["session"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut guard = lock(&self.0);
        let id = args.required_str("session")?;
        guard.session(id)?;
        let Sessions {
            components: types,
            open,
            ..
        } = &mut *guard;
        let session = open.get_mut(id).expect("checked above");
        let world = &mut session.world;
        let value = match tool {
            "ecs_spawn" => {
                if world.alive_count() >= MAX_ENTITIES {
                    return Err(ToolError::failed(format!(
                        "a session holds at most {MAX_ENTITIES} entities"
                    )));
                }
                let given = args
                    .get("components")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let entity = world.spawn();
                for (name, value) in given {
                    let Some(kind) = types.iter().find(|kind| kind.name == name) else {
                        let _ = world.despawn(entity);
                        return Err(ToolError::invalid(
                            format!("/components/{name}"),
                            "unknown component",
                        ));
                    };
                    if let Err(message) = (kind.insert)(world, entity, value) {
                        let _ = world.despawn(entity);
                        return Err(ToolError::invalid(format!("/components/{name}"), message));
                    }
                }
                json!({ "entity": entity_id(entity), "components": components_of(types, world, entity) })
            }
            "ecs_set" => {
                let entity = parse_entity(world, args.required_str("entity")?)?;
                let name = args.required_str("component")?;
                let kind = types
                    .iter()
                    .find(|kind| kind.name == name)
                    .ok_or_else(|| ToolError::invalid("/component", "unknown component"))?;
                let value = args.get("value").cloned().unwrap_or(Value::Null);
                (kind.insert)(world, entity, value)
                    .map_err(|message| ToolError::invalid("/value", message))?;
                json!({ "entity": entity_id(entity), "components": components_of(types, world, entity) })
            }
            "ecs_despawn" => {
                let entity = parse_entity(world, args.required_str("entity")?)?;
                world
                    .despawn(entity)
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                json!({ "despawned": entity_id(entity), "alive": world.alive_count() })
            }
            "ecs_query" => {
                let with: Vec<&str> = args
                    .get("with")
                    .and_then(Value::as_array)
                    .map(|names| names.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let limit = args.u64("limit").unwrap_or(50) as usize;
                let world = &*world;
                let matches: Vec<(Entity, Value)> = world
                    .entities()
                    .map(|entity| (entity, components_of(types, world, entity)))
                    .filter(|(_, components)| {
                        with.iter().all(|name| components.get(*name).is_some())
                    })
                    .collect();
                let total = matches.len();
                let entities: Vec<Value> = matches
                    .into_iter()
                    .take(limit)
                    .map(|(entity, components)| json!({ "entity": entity_id(entity), "components": components }))
                    .collect();
                json!({ "session": id, "tick": session.tick, "total": total, "entities": entities })
            }
            "ecs_schedule" => serde_json::from_str(&world.system_graph_json())
                .map_err(|err| ToolError::failed(err.to_string()))?,
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

fn components_of(types: &[ComponentType], world: &World, entity: Entity) -> Value {
    let mut map = serde_json::Map::new();
    for kind in types {
        if let Some(value) = (kind.get)(world, entity) {
            map.insert(kind.name.to_string(), value);
        }
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    fn registry() -> Registry {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(EcsSurface(sessions)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn module_surfaces_reach_sessions_through_session_access() {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let access: Arc<dyn SessionAccess> = sessions;
        assert_eq!(access.ids(), ["s1"]);
        let tick = access
            .with_session("s1", |session| {
                session.step_ticks(4);
                *session.get_or_insert_with(|| 0u8) += 1;
                assert!(session.get::<World>().is_some(), "the world is a part");
                Ok(session.tick())
            })
            .unwrap();
        assert_eq!(tick, 4);
        let nested = access.with_session("s1", |_| access.with_session("s1", |_| Ok(())));
        assert!(nested.is_err(), "a nested call fails rather than hang");
        let missing = access.with_session("s9", |_| Ok(())).unwrap_err();
        assert!(missing.to_string().contains("s1"), "{missing}");
        let kept = access.with_session("s1", |session| Ok(session.get::<u8>().copied()));
        assert_eq!(kept.unwrap(), Some(1), "a part stays with its session");
    }

    #[derive(Clone, Debug, PartialEq, Reflect)]
    struct Health {
        current: i32,
        regen: f32,
    }
    impl Component for Health {}

    #[test]
    fn reflected_components_are_set_and_queried_by_name() {
        let sessions = Sessions::new(vec![ComponentType::reflect::<Health>()], Vec::new());
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(EcsSurface(sessions)).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let spawned = call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": { "Health": { "current": 3, "regen": 0.5 } } }),
        )
        .unwrap();
        let entity = spawned["entity"].as_str().unwrap().to_string();
        assert_eq!(
            spawned["components"]["Health"],
            json!({ "current": 3, "regen": 0.5 })
        );
        let set = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": entity, "component": "Health", "value": { "current": 7 } }),
        )
        .unwrap();
        assert_eq!(
            set["components"]["Health"],
            json!({ "current": 7, "regen": 0.5 })
        );
        let wrong = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": entity, "component": "Health", "value": { "mana": 1 } }),
        );
        assert!(wrong.is_err());
        let found = call(
            &mut registry,
            "ecs_query",
            json!({ "session": "s1", "with": ["Health"] }),
        )
        .unwrap();
        assert_eq!(found["total"], 1);
        assert_eq!(found["entities"][0]["components"]["Health"]["current"], 7);
    }

    #[test]
    fn a_moving_entity_steps_snapshots_and_restores() {
        let mut registry = registry();
        let open = call(&mut registry, "session_open", json!({})).unwrap();
        assert_eq!(open["session"], "s1");
        assert_eq!(open["systems"], json!(["motion"]));
        let spawned = call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": {
                "Name": "crate",
                "Transform": { "translation": [0, 0, 0] },
                "Velocity": { "linear": [60, 0, 0] }
            }}),
        )
        .unwrap();
        let entity = spawned["entity"].as_str().unwrap().to_string();
        assert_eq!(entity, "0v1");
        assert_eq!(
            spawned["components"]["Transform"]["scale"],
            json!([1.0, 1.0, 1.0])
        );
        let snap = call(
            &mut registry,
            "session_snapshot",
            json!({ "session": "s1" }),
        )
        .unwrap();
        let first = call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 30 }),
        )
        .unwrap();
        assert_eq!(first["tick"], 30);
        let moved = call(
            &mut registry,
            "ecs_query",
            json!({ "session": "s1", "with": ["Velocity"] }),
        )
        .unwrap();
        let x = moved["entities"][0]["components"]["Transform"]["translation"][0]
            .as_f64()
            .unwrap();
        assert!(
            (x - 30.0).abs() < 1e-3,
            "60 units/s for half a second moves 30 units, got {x}"
        );
        let restored = call(
            &mut registry,
            "session_restore",
            json!({ "session": "s1", "snapshot": snap["snapshot"] }),
        )
        .unwrap();
        assert_eq!(restored["tick"], 0);
        let again = call(
            &mut registry,
            "session_step",
            json!({ "session": "s1", "ticks": 30 }),
        )
        .unwrap();
        assert_eq!(
            again["hash"], first["hash"],
            "replaying from a snapshot is deterministic"
        );
    }

    #[test]
    fn edits_queries_and_errors_name_the_problem() {
        let mut registry = registry();
        call(&mut registry, "session_open", json!({})).unwrap();
        let a = call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap();
        let a = a["entity"].as_str().unwrap().to_string();
        call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": { "Name": "b" } }),
        )
        .unwrap();
        let set = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": a, "component": "Velocity", "value": { "linear": [1, 2, 3] } }),
        )
        .unwrap();
        assert_eq!(
            set["components"]["Velocity"]["linear"],
            json!([1.0, 2.0, 3.0])
        );
        let named = call(
            &mut registry,
            "ecs_query",
            json!({ "session": "s1", "with": ["Name"] }),
        )
        .unwrap();
        assert_eq!(named["total"], 1);
        let bad = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": a, "component": "Velocity", "value": { "speed": 1 } }),
        )
        .unwrap_err();
        assert!(matches!(bad, ToolError::InvalidInput { ref pointer, .. } if pointer == "/value"));
        let unknown = call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": { "Health": 3 } }),
        )
        .unwrap_err();
        assert!(
            matches!(unknown, ToolError::InvalidInput { ref pointer, .. } if pointer == "/components/Health")
        );
        call(
            &mut registry,
            "ecs_despawn",
            json!({ "session": "s1", "entity": a }),
        )
        .unwrap();
        let gone = call(
            &mut registry,
            "ecs_despawn",
            json!({ "session": "s1", "entity": a }),
        )
        .unwrap_err();
        assert!(matches!(gone, ToolError::NotFound { .. }));
        let missing = call(&mut registry, "session_step", json!({ "session": "s9" })).unwrap_err();
        assert!(missing.to_string().contains("Open sessions: s1."));
        let schedule = call(&mut registry, "ecs_schedule", json!({ "session": "s1" })).unwrap();
        assert_eq!(schedule["systems"][0]["writes"], json!(["Transform"]));
        call(&mut registry, "session_close", json!({ "session": "s1" })).unwrap();
        assert!(call(&mut registry, "ecs_query", json!({ "session": "s1" })).is_err());
    }

    #[test]
    fn sessions_are_capped() {
        let mut registry = registry();
        for _ in 0..MAX_SESSIONS {
            call(&mut registry, "session_open", json!({})).unwrap();
        }
        assert!(call(&mut registry, "session_open", json!({})).is_err());
    }
}
