//! `session_*` and `ecs_*`: throwaway headless worlds that agents step, query and snapshot.
//!
//! A session is an in-process [`World`] that starts paused at tick 0 and advances only when an
//! agent steps it (EMCP-D6). It never touches the project. Its component types and systems come
//! from a [`Sessions`] setup: [`Sessions::sandbox`] has `Name`, `Transform` and `Velocity` with a
//! `motion` system, until games register their own, and a player's `Pawn`, moved by its
//! `sandbox.move` input, with `Objective`s for `session_observe`, the bots' per-player view
//! (VER-11).
//!
//! [`SessionStore`] is the host's [`SessionAccess`] (MCP-15): a module's own surface gets the
//! [`SharedSessions`] as an `Arc<dyn SessionAccess>` and reaches a session's world, kernel and its
//! own per-session parts through [`SessionMut`], without depending on this crate.

use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_agent_surface::session::{SessionAccess, SessionMut};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
pub use euc_ecs::ComponentType;
use euc_ecs::{Component, Entity, Resource, SystemDesc, World, WorldDesc};
use euc_input::{PlayerSlot, SessionInput};
use euc_reflect::settings::{Catalogue, Scope, SessionValues, SettingValue, Values};
#[cfg(test)]
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use euc_kernel::{AppDesc, SessionKernel};

/// Session ticks per second. One `session_step` tick is 1/60 s of simulated time.
pub const TICK_HZ: u32 = 60;
/// Sessions open at once on one registry, in this process and in children together. The cap is
/// per registry: `serve --http` makes one for each MCP session (at most 32), so over HTTP it is
/// per MCP session. The server-wide bound on session children is
/// [`MAX_CHILDREN`](crate::process::MAX_CHILDREN), shared by every registry (MCP-30).
pub(crate) const MAX_SESSIONS: usize = 8;
/// Most live entities a session's world holds; `ecs_spawn` refuses past it.
const MAX_ENTITIES: usize = 10_000;
pub(crate) use euc_agent_surface::session::{session_arg, MAX_STEP};
const MAX_SNAPSHOTS: usize = 16;
/// How far `session_observe` sees by default, in metres, and the most entities it lists.
const OBSERVE_RADIUS_M: f64 = 50.0;
const OBSERVE_LIMIT: u64 = 8;
const OBSERVE_MAX: u64 = 64;
/// The sandbox action that moves a pawn: x along world X, y along world Z.
const MOVE_ACTION: &str = "sandbox.move";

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

/// A player's pawn: the `pawn_move` system sets its `Velocity` along world X and Z from the
/// player's `sandbox.move` input each tick, `speed` m/s at full stick. `session_observe` finds a
/// player by it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pawn {
    pub player: u8,
    pub speed: f32,
}
impl Component for Pawn {}

impl Default for Pawn {
    fn default() -> Self {
        Self {
            player: 0,
            speed: 4.0,
        }
    }
}

/// An objective as the HUD shows it: done or not, where its marker points, and whether the
/// game can still reach it (`None` when it has no way to tell).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Objective {
    pub id: String,
    pub done: bool,
    pub target: Option<[f32; 3]>,
    pub reachable: Option<bool>,
}
impl Component for Objective {}

/// The tick the world's systems are running, set before each tick's schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionTick(pub u64);
impl Resource for SessionTick {}

/// Moves each pawn by its player's frame for this tick: the one injected for it, else the
/// latest before it, so held input stays held.
#[allow(deprecated)]
fn pawn_move(world: &mut World) {
    let tick = world.resource::<SessionTick>().map_or(0, |t| t.0);
    let mut moves: Vec<(Entity, f32, f32)> = Vec::new();
    if let Some(input) = world.resource::<SessionInput>() {
        let axes = input.assembler.schema().axes();
        let index = |suffix: &str| {
            axes.iter()
                .position(|a| a.name == format!("{MOVE_ACTION}.{suffix}"))
        };
        let (x, z) = (index("x"), index("y"));
        for entity in world.entities_with_both::<Pawn, Velocity>() {
            let Some(pawn) = world.get::<Pawn>(entity) else {
                continue;
            };
            let frame = input.injected.latest(PlayerSlot(pawn.player), tick);
            let axis = |i: Option<usize>| {
                i.and_then(|i| frame.and_then(|f| f.axes.get(i).copied()))
                    .unwrap_or(0.0)
                    .clamp(-1.0, 1.0)
            };
            moves.push((entity, axis(x) * pawn.speed, axis(z) * pawn.speed));
        }
    }
    for (entity, x, z) in moves {
        if let Some(velocity) = world.get_mut::<Velocity>(entity) {
            velocity.linear[0] = x;
            velocity.linear[2] = z;
        }
    }
}

/// `player`'s view for `session_observe`: what a player could know, and with `oracle` what the
/// engine knows for detectors.
#[allow(deprecated)]
fn observe(
    world: &World,
    tick: u64,
    player: u8,
    radius: f64,
    limit: usize,
    oracle: bool,
) -> Result<Value, ToolError> {
    let pawn = world
        .entities_with::<Pawn>()
        .into_iter()
        .find(|e| world.get::<Pawn>(*e).is_some_and(|p| p.player == player))
        .ok_or_else(|| {
            ToolError::not_found(
                format!("a pawn for player {player}"),
                format!("Spawn one: ecs_spawn with {{\"Pawn\": {{\"player\": {player}}}, \"Transform\": {{}}, \"Velocity\": {{}}}}."),
            )
        })?;
    let at = world
        .get::<Transform>(pawn)
        .map_or([0.0; 3], |t| t.translation);
    let velocity = world.get::<Velocity>(pawn).map_or([0.0; 3], |v| v.linear);
    let distance = |p: [f32; 3]| {
        (0..3)
            .map(|i| (f64::from(p[i]) - f64::from(at[i])).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let mut visible: Vec<(f64, u64, Value)> = world
        .entities_with_both::<Name, Transform>()
        .into_iter()
        .filter(|e| *e != pawn)
        .filter_map(|e| {
            let pos = world.get::<Transform>(e)?.translation;
            let d = distance(pos);
            (d <= radius).then(|| {
                let kind = world
                    .get::<Name>(e)
                    .map(|n| n.0.clone())
                    .unwrap_or_default();
                (
                    d,
                    e.to_bits(),
                    json!({ "id": e.to_bits(), "entity": e.agent_id(), "kind": kind, "pos": pos }),
                )
            })
        })
        .collect();
    visible.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    visible.truncate(limit);
    let mut objectives: Vec<&Objective> = world
        .entities_with::<Objective>()
        .into_iter()
        .filter_map(|e| world.get::<Objective>(e))
        .collect();
    objectives.sort_by(|a, b| a.id.cmp(&b.id));
    let mut out = json!({
        "player": player,
        "tick": tick,
        "entity": pawn.agent_id(),
        "pose": at,
        "velocity": velocity,
        // The sandbox has no ground or gravity.
        "on_ground": true,
        "nav_cell": null,
        "visible": visible.into_iter().map(|(.., v)| v).collect::<Vec<_>>(),
        "objectives": objectives,
    });
    if oracle {
        let mut bodies: Vec<(u64, f64)> = world
            .entities_with_both::<Transform, Velocity>()
            .into_iter()
            .filter(|e| *e != pawn)
            .filter_map(|e| {
                let pos = world.get::<Transform>(e)?.translation;
                let v = world.get::<Velocity>(e)?.linear;
                (distance(pos) <= radius).then(|| {
                    let speed = v.iter().map(|c| f64::from(*c).powi(2)).sum::<f64>().sqrt();
                    (e.to_bits(), speed)
                })
            })
            .collect();
        bodies.sort_by_key(|b| b.0);
        out["oracle"] = json!({
            "falling": false,
            "ground_height": null,
            "kill_z": null,
            "in_bounds": true,
            // The sandbox has no mass: energy is for one kilogram.
            "bodies": bodies.iter().map(|(id, speed)| json!([id, speed, 0.5 * speed * speed])).collect::<Vec<_>>(),
        });
    }
    Ok(out)
}

fn vector(len: usize) -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": len, "maxItems": len })
}

/// The session's tick rate in hertz, as a world resource, so a system's step is `1 / rate`
/// seconds. `kernel_set_tick_rate` changes it; it starts at [`TICK_HZ`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickRate(pub u32);
impl Resource for TickRate {}

/// What `session_restore` puts back.
#[derive(Clone)]
struct Snapshot {
    name: String,
    tick: u64,
    /// The world's entities and components.
    text: String,
    /// The physics world, if there was one: bodies' speeds and contacts are in no component.
    physics: Option<euc_physics::PhysicsSnapshot>,
}

pub(crate) struct Session {
    id: String,
    pub(crate) world: World,
    pub(crate) tick: u64,
    snapshots: Vec<Snapshot>,
    next_snapshot: u32,
    pub(crate) kernel: SessionKernel,
    /// The session's `Session` settings (MCP-22): checked against the catalogue when the session
    /// opens and by `session_set`, never saved. A module's surface reads them as a part.
    pub(crate) settings: SessionValues,
    /// What modules' surfaces keep on this session; dropped with it.
    parts: BTreeMap<TypeId, Box<dyn Any + Send>>,
    /// The calls that changed the session, in order ([`RecordedCall`]).
    pub(crate) log: Vec<RecordedCall>,
    /// The game plugin the world runs, with the library that holds its code. Declared last, so
    /// the world and every part drop before the library unloads.
    _plugin: Option<euc_script::ScriptHost>,
}

/// One call that changed a session: the tick it ran at, the tool and its arguments.
/// `(session_open, calls)` replays the session ([`crate::replay_calls`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordedCall {
    pub tick: u64,
    pub tool: String,
    pub args: Value,
}

impl Session {
    /// Runs the aim assist the game set on the session's input, if any, on this tick's frames
    /// (INPUT-17), so `input_aim_assist_trace` reads what the session played.
    fn run_input_assist(&mut self) {
        let hz = self.kernel.app.clock().tick_rate().max(1);
        let tick = self.tick;
        if let Some(input) = self.world.resource_mut::<SessionInput>() {
            input.run_assist(tick, 1.0 / hz as f32);
        }
    }

    /// Runs the world's systems for `ticks` fixed ticks, and the kernel's `Tick` phase with them.
    pub(crate) fn step_ticks(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.kernel.app.step_ticks(1);
            self.world.insert_resource(SessionTick(self.tick));
            self.run_input_assist();
            self.world.run_schedule();
            self.tick += 1;
        }
    }
}

/// The open sessions and the setup every new session gets. Shared by the session and ECS
/// surfaces through [`SharedSessions`].
pub struct Sessions {
    components: Arc<[ComponentType]>,
    systems: Vec<SessionSystem>,
    pub(crate) open: BTreeMap<String, Session>,
    next_id: u32,
    /// Networked sessions (MCP-10), beside the plain ones and under their own ids.
    pub(crate) net: crate::net_session::NetSessions,
    pub(crate) next_net_id: u32,
    /// The wall budget of a live networked stepping call, in seconds: [`NET_CALL_BUDGET_S`],
    /// or the project's `mcp.netsim_call_budget_s` (MCP-40). A replayed call has none (MCP-37).
    ///
    /// [`NET_CALL_BUDGET_S`]: crate::net_session::NET_CALL_BUDGET_S
    pub(crate) net_call_budget_s: f64,
    /// A game plugin library every new session's world registers (process sessions).
    plugin: Option<PathBuf>,
    /// Deterministic workers each new session's world runs its jobs on; 0 is the calling thread.
    workers: usize,
    /// The settings catalogue `Session` values are checked against; `None` until a registry is
    /// built over the store, which loads the project's (or a test sets its own).
    catalogue: Option<Arc<Catalogue>>,
}

impl Sessions {
    /// Whether `id` names an open session of either kind.
    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.open.contains_key(id) || self.net.contains_key(id)
    }

    /// Every open session's id, plain ones first.
    pub(crate) fn open_ids(&self) -> Vec<&String> {
        self.open.keys().chain(self.net.keys()).collect()
    }
}

pub type SharedSessions = Arc<SessionStore>;

/// The open sessions behind their lock: the host's [`SessionAccess`] (MCP-15).
pub struct SessionStore(Mutex<Sessions>);

impl SessionStore {
    /// Every session opened from now on loads the game plugin library at `path` into its
    /// world. `eucalyptus-mcp headless` sets it, so a game's code runs only in a child process.
    pub fn set_plugin(&self, path: Option<PathBuf>) {
        lock_store(self).plugin = path;
    }

    /// Sessions opened from now on run their world's jobs on `workers` deterministic workers.
    pub fn set_workers(&self, workers: usize) {
        lock_store(self).workers = workers;
    }

    /// The wall budget of every live networked stepping call from now on, in seconds
    /// (`mcp.netsim_call_budget_s`, MCP-40). A replayed call has none.
    pub(crate) fn set_net_call_budget_s(&self, budget_s: f64) {
        lock_store(self).net_call_budget_s = budget_s;
    }

    /// The settings catalogue sessions check their `Session` values against, from now on.
    pub fn set_catalogue(&self, catalogue: Catalogue) {
        lock_store(self).catalogue = Some(Arc::new(catalogue));
    }

    pub(crate) fn has_catalogue(&self) -> bool {
        lock_store(self).catalogue.is_some()
    }

    /// The settings catalogue, if one is set.
    pub(crate) fn settings_catalogue(&self) -> Option<Arc<Catalogue>> {
        lock_store(self).catalogue.clone()
    }

    /// Checks `session_open`'s `settings` (a JSON object, or absent) as the session would.
    pub(crate) fn check_settings(&self, settings: Option<&Value>) -> Result<(), ToolError> {
        let catalogue = lock_store(self).catalogue();
        session_values(&catalogue, settings).map(|_| ())
    }

    /// Whether `id` names a session open in this process, plain or networked.
    pub(crate) fn is_open(&self, id: &str) -> bool {
        lock_store(self).is_open(id)
    }

    /// Plain (not networked) sessions open in this process.
    pub(crate) fn plain_count(&self) -> usize {
        lock_store(self).open.len()
    }

    /// Networked sessions open in this process.
    pub(crate) fn net_count(&self) -> usize {
        lock_store(self).net.len()
    }

    /// The tick of the open in-process session `id`.
    pub(crate) fn tick_of(&self, id: &str) -> Option<u64> {
        lock_store(self).open.get(id).map(|session| session.tick)
    }

    /// Appends `call` to session `id`'s log, when it is still open.
    pub(crate) fn record(&self, id: &str, call: RecordedCall) {
        if let Some(session) = lock_store(self).open.get_mut(id) {
            session.log.push(call);
        }
    }
}

fn lock_store(store: &SessionStore) -> MutexGuard<'_, Sessions> {
    store.0.lock().unwrap_or_else(PoisonError::into_inner)
}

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
            components: components.into(),
            systems,
            open: BTreeMap::new(),
            next_id: 1,
            net: BTreeMap::new(),
            next_net_id: 1,
            net_call_budget_s: crate::net_session::NET_CALL_BUDGET_S,
            plugin: None,
            workers: 0,
            catalogue: None,
        })))
    }

    /// `Name`, `Transform` and `Velocity`, moved by a `motion` system, and `Pawn` and
    /// `Objective`, with a `pawn_move` system before it.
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
                ComponentType::of::<Pawn>(
                    "Pawn",
                    json!({
                        "type": "object",
                        "properties": {
                            "player": { "type": "integer", "minimum": 0, "maximum": 255 },
                            "speed": { "type": "number" }
                        },
                        "additionalProperties": false
                    }),
                ),
                ComponentType::of::<Objective>(
                    "Objective",
                    json!({
                        "type": "object",
                        "properties": {
                            "id": { "type": "string" },
                            "done": { "type": "boolean" },
                            "target": { "anyOf": [vector(3), { "type": "null" }] },
                            "reachable": { "type": ["boolean", "null"] }
                        },
                        "additionalProperties": false
                    }),
                ),
            ],
            vec![
                (
                    SystemDesc {
                        name: "pawn_move",
                        reads: &["Pawn"],
                        writes: &["Velocity"],
                    },
                    pawn_move as fn(&mut World),
                ),
                (
                    SystemDesc {
                        name: "motion",
                        reads: &["Velocity"],
                        writes: &["Transform"],
                    },
                    motion as fn(&mut World),
                ),
            ],
        )
    }

    fn new_world(&self) -> World {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(TickRate(TICK_HZ));
        for component in self.components.iter() {
            component.register(&mut world);
        }
        for (desc, run) in &self.systems {
            world.add_system_with(*desc, *run);
        }
        // The systems run in the order they are listed (ECS-12e).
        let names: Vec<&'static str> = self.systems.iter().map(|(desc, _)| desc.name).collect();
        world.chain(euc_ecs::ScheduleLabel::Tick, &names);
        world
    }

    pub(crate) fn session(&mut self, id: &str) -> Result<&mut Session, ToolError> {
        if !self.open.contains_key(id) {
            if self.net.contains_key(id) {
                return Err(ToolError::failed(format!(
                    "`{id}` is a networked session: read a side with netsim_observe, and see \
                     the other netsim_* tools"
                )));
            }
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

    fn catalogue(&self) -> Arc<Catalogue> {
        self.catalogue
            .clone()
            .unwrap_or_else(|| Arc::new(Catalogue::new(Vec::new())))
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
        // The store's lock is held while a session closure runs, so locking again would hang
        // this thread for good (MCP-26).
        assert!(
            !IN_SESSION.get(),
            "SessionAccess::ids called inside with_session: read the ids before the closure"
        );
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
            self.world.insert_resource(SessionTick(self.tick));
            self.run_input_assist();
            self.world.run_schedule();
            self.tick += 1;
        }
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
        if ty == TypeId::of::<SessionValues>() {
            return Some(&self.settings);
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
        // A session's settings change only through `session_set`, which checks them.
        if ty != TypeId::of::<World>() && ty != TypeId::of::<SessionValues>() {
            self.parts.insert(ty, part);
        }
    }
}

pub(crate) fn lock(sessions: &SharedSessions) -> MutexGuard<'_, Sessions> {
    sessions.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The world's state hash, `World::state_hash` (ECS-24): FNV-1a over its state view, which
/// leaves out cosmetic components. Equal hashes mean equal simulation state.
pub(crate) fn state_hash(world: &World) -> Result<String, ToolError> {
    let hash = world
        .state_hash()
        .map_err(|err| ToolError::failed(err.to_string()))?;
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
                "Opens a headless world, paused at tick 0, with the sandbox components and systems. Returns its id. Up to 8 sessions stay open at once. With mode `process` the world runs in its own child process, from a warm pool when one is ready: a game plugin library, a crash or a runaway world cannot take the server down, and the session has a memory and wall-time limit. Process session ids start with `p`; every session tool works on them the same way. `settings` sets the session's `Session` settings: each must be one the engine reads (`live`), and a `restart` one keeps its value while the session is open.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"components": {"type": "array", "items": {"type": "string"}}, "session": {"type": "string"}, "settings": {"type": "object"}, "systems": {"type": "array", "items": {"type": "string"}}, "tick": {"type": "integer"}, "tick_hz": {"type": "integer"}}, "required": ["components", "session", "settings", "systems", "tick", "tick_hz"]}))
            .version(2)
            .example("A sandbox world", serde_json::json!({}))
            .example(
                "A game plugin in its own process",
                serde_json::json!({"mode": "process", "plugin": "target/debug/libmy_game.so", "memory_mb": 2048, "wall_s": 600}),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "mode": { "enum": ["in_process", "process"], "default": "in_process", "description": "Where the world runs: in this server, or in a child process." },
                    "plugin": { "type": "string", "minLength": 1, "description": "A game plugin library (cdylib) the world registers; process sessions only." },
                    "memory_mb": { "type": "integer", "minimum": 256, "maximum": 131072, "description": "Process sessions: memory past which the child is stopped (default mcp.session_default_memory_mb)." },
                    "wall_s": { "type": "integer", "minimum": 10, "maximum": 86400, "description": "Process sessions: wall time after which the session is closed (default mcp.session_default_wall_s)." },
                    "id": { "type": "string", "pattern": "^[a-z][a-z0-9]{0,15}$", "description": "Open the session under this id instead of the next `s<n>`; a host names its process sessions this way." },
                    "settings": settings_arg()
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "session_run_until",
                "Run until a condition",
                "Steps the session tick by tick until a component value meets a condition or max_ticks pass, checking after each tick, so there is no need to poll. Returns the tick, whether the condition was met, the last value read and the state hash.",
                Permission::SessionManage,
            )
            .example(
                "Until the crate has fallen below 1 m",
                serde_json::json!({"session": "s1", "until": {"entity": "0v1", "component": "Transform", "pointer": "/translation/1", "below": 1.0}, "max_ticks": 600}),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "until": {
                        "type": "object",
                        "description": "A component value to watch on one entity: equal to `equals`, or above `above`, or below `below`.",
                        "properties": {
                            "entity": { "type": "string", "description": "An entity id such as `0v1`." },
                            "component": { "type": "string" },
                            "pointer": { "type": "string", "description": "A JSON Pointer into the component's JSON, such as `/translation/1`; empty for the whole value.", "default": "" },
                            "equals": { "description": "Met when the value equals this." },
                            "above": { "type": "number" },
                            "below": { "type": "number" }
                        },
                        "required": ["entity", "component"],
                        "additionalProperties": false
                    },
                    "max_ticks": { "type": "integer", "minimum": 1, "maximum": MAX_STEP }
                },
                "required": ["session", "until", "max_ticks"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "session_call_log",
                "Read a session's call log",
                "Every call that changed the session, with the tick it ran at, and the session's tick and state hash now. Replaying the calls on a fresh session gives the same hash (`eucalyptus-mcp replay`).",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"calls": {"type": "array"}, "hash": {"type": "string"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["calls", "hash", "session", "tick"]}))
            .example("A session's calls", serde_json::json!({"session": "s1"}))
            .input(only_session.clone()),
            ToolDesc::new(
                "session_step",
                "Step a session",
                "Runs the session's systems for a number of ticks (60 per simulated second). Returns the tick, the live entity count, and a state hash: equal hashes mean equal state.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"alive": {"type": "integer"}, "hash": {"type": "string"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["alive", "hash", "session", "tick"]}))
            .example("Step a session", serde_json::json!({"session": "s1"}))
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
                "Saves the session's state in memory, its physics included, and returns a snapshot id for session_restore.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"bytes": {"type": "integer"}, "session": {"type": "string"}, "snapshot": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["bytes", "session", "snapshot", "tick"]}))
            .example("Snapshot a session", serde_json::json!({"session": "s1"}))
            .input(only_session.clone()),
            ToolDesc::new(
                "session_restore",
                "Restore a snapshot",
                "Puts the session back to a snapshot: entities, components, physics and tick.",
                Permission::SessionManage,
            )
            .example("Go back to a snapshot", serde_json::json!({"session": "s1", "snapshot": "snap1"}))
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
                "session_observe",
                "Observe as a player",
                "A player's read-only view, the one playtest bots act on: their pawn's pose and velocity, the named entities they can see (nearest first, within `radius`, at most `limit`) and the objectives, as the HUD shows them. With `oracle` it adds what only the engine knows, for detectors: fall state, ground, kill-Z, bounds and nearby bodies' speeds and energies. A player's pawn is the entity whose `Pawn` names them.",
                Permission::WorldRead,
            )
            .example("Player 0's view", serde_json::json!({"session": "s1"}))
            .example(
                "Player 1 with the detectors' fields",
                serde_json::json!({"session": "s1", "player": 1, "oracle": true}),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "player": { "type": "integer", "minimum": 0, "maximum": 255, "default": 0 },
                    "radius": { "type": "number", "exclusiveMinimum": 0, "default": OBSERVE_RADIUS_M, "description": "How far the player sees, in metres." },
                    "limit": { "type": "integer", "minimum": 0, "maximum": OBSERVE_MAX, "default": OBSERVE_LIMIT, "description": "The most visible entities listed." },
                    "oracle": { "type": "boolean", "default": false, "description": "Add the engine's privileged fields, for detectors; bots never read them." }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "session_set",
                "Change a session setting",
                "Changes one `Session` setting of an open session, for the rest of the session; nothing is saved. The setting must be one the engine reads (`live`), and a `restart` setting keeps the value it opened with. Returns the value the session now has.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"key": {"type": "string"}, "session": {"type": "string"}, "settings": {"type": "object"}, "value": {"type": ["boolean", "number", "string"]}}, "required": ["key", "session", "settings", "value"]}))
            .example(
                "Competitive rules for a session",
                serde_json::json!({"session": "s1", "key": "gameplay.competitive", "value": true}),
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "key": { "type": "string", "minLength": 1, "description": "A `Session` setting's key, such as `gameplay.competitive`." },
                    "value": { "type": ["boolean", "number", "string"], "description": "The new value, as the setting's kind takes it." }
                },
                "required": ["session", "key", "value"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "session_get",
                "Read a session's settings",
                "The `Session` settings an open session was given, by `session_open` or `session_set`. A setting not listed has the game's value.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"session": {"type": "string"}, "settings": {"type": "object"}}, "required": ["session", "settings"]}))
            .example("A session's settings", serde_json::json!({"session": "s1"}))
            .input(only_session.clone()),
            ToolDesc::new(
                "session_close",
                "Close a session",
                "Closes a session and frees its world and snapshots.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"closed": {"type": "string"}, "open": {"type": "array"}}, "required": ["closed", "open"]}))
            .example("Close a session", serde_json::json!({"session": "s1"}))
            .input(only_session),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut sessions = lock(&self.0);
        if let Some(result) = crate::net_session::session_tool(&mut sessions, tool, &args, ctx) {
            return result.map(Into::into);
        }
        let value = match tool {
            "session_open" => {
                if args.str("mode") == Some("process") {
                    return Err(ToolError::failed(
                        "this server runs no process sessions; eucalyptus-mcp serve does",
                    ));
                }
                if args.str("plugin").is_some() {
                    return Err(ToolError::invalid(
                        "/plugin",
                        "a game plugin runs only in a process session: add \"mode\": \"process\"",
                    ));
                }
                // Checked before an id is taken, so a refusal leaves nothing behind.
                let mut settings = session_values(&sessions.catalogue(), args.0.get("settings"))?;
                settings.open();
                if sessions.open.len() >= MAX_SESSIONS {
                    return Err(ToolError::failed(format!(
                        "{MAX_SESSIONS} sessions are open; close one with session_close"
                    )));
                }
                let id = match args.str("id") {
                    Some(id) if sessions.is_open(id) => {
                        return Err(ToolError::invalid("/id", format!("session `{id}` is open")));
                    }
                    Some(id) => id.to_string(),
                    // Skips ids a caller chose with `id`.
                    None => loop {
                        let id = format!("s{}", sessions.next_id);
                        sessions.next_id += 1;
                        if !sessions.is_open(&id) {
                            break id;
                        }
                    },
                };
                let mut world = sessions.new_world();
                // The session's kernel boots from its resolved settings (KERN-23): the
                // catalogue's defaults with the session's values last. The sandbox has no game
                // of its own, so its tick rate stays the sandbox's.
                let mut resolved = sessions.catalogue().resolve(&Values::new(), None);
                settings.apply(&mut resolved);
                let desc = AppDesc::from_settings(&resolved)
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                let kernel = SessionKernel::from_desc(
                    AppDesc {
                        tick_rate: TICK_HZ,
                        ..desc
                    },
                    sessions.workers,
                )
                .map_err(|err| ToolError::failed(err.to_string()))?;
                world.set_job_system(Arc::clone(&kernel.jobs));
                let plugin = match &sessions.plugin {
                    Some(path) => {
                        let mut host = euc_script::ScriptHost::new();
                        host.load_plugin(path, &mut world).map_err(|err| {
                            ToolError::failed(format!("{}: {err}", path.display()))
                        })?;
                        Some(host)
                    }
                    None => None,
                };
                let systems: Vec<&str> = world.system_names().collect();
                let mut out = json!({
                    "session": id,
                    "tick": 0,
                    "tick_hz": TICK_HZ,
                    "components": sessions.component_names(),
                    "systems": systems,
                    "settings": values_json(settings.values())
                });
                if let Some((name, version)) = plugin.as_ref().and_then(|host| host.plugin()) {
                    out["plugin"] = json!({ "name": name, "version": version });
                }
                sessions.open.insert(
                    id.clone(),
                    Session {
                        id,
                        world,
                        tick: 0,
                        snapshots: Vec::new(),
                        next_snapshot: 1,
                        kernel,
                        settings,
                        parts: BTreeMap::new(),
                        log: Vec::new(),
                        _plugin: plugin,
                    },
                );
                out
            }
            "session_run_until" => {
                let id = args.required_str("session")?;
                let max = args.u64("max_ticks").unwrap_or(1);
                let until = args.0.get("until").cloned().unwrap_or_default();
                let components = sessions.components.clone();
                let session = sessions.session(id)?;
                let condition = Condition::parse(&until, &components, &session.world)?;
                let start = session.tick;
                let mut value = condition.read(&components, &session.world);
                let mut met = false;
                while session.tick - start < max {
                    session.step_ticks(1);
                    value = condition.read(&components, &session.world);
                    if condition.met(value.as_ref()) {
                        met = true;
                        break;
                    }
                }
                json!({
                    "session": id,
                    "tick": session.tick,
                    "ticks_run": session.tick - start,
                    "met": met,
                    "value": value,
                    "hash": state_hash(&session.world)?
                })
            }
            "session_call_log" => {
                let id = args.required_str("session")?;
                let session = sessions.session(id)?;
                json!({
                    "session": id,
                    "tick": session.tick,
                    "hash": state_hash(&session.world)?,
                    "calls": session.log
                })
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
                let physics = session.world.resource::<euc_physics::PhysicsWorld>();
                session.snapshots.push(Snapshot {
                    name: snapshot.clone(),
                    tick: session.tick,
                    text,
                    physics: physics.map(euc_physics::PhysicsWorld::snapshot),
                });
                json!({ "session": id, "snapshot": snapshot, "tick": session.tick, "bytes": bytes })
            }
            "session_restore" => {
                let id = args.required_str("session")?;
                let wanted = args.required_str("snapshot")?;
                let session = sessions.session(id)?;
                let Some(Snapshot {
                    tick,
                    text,
                    physics,
                    ..
                }) = session
                    .snapshots
                    .iter()
                    .find(|snapshot| snapshot.name == wanted)
                    .cloned()
                else {
                    let kept: Vec<&str> = session
                        .snapshots
                        .iter()
                        .map(|snapshot| snapshot.name.as_str())
                        .collect();
                    return Err(ToolError::not_found(
                        format!("snapshot `{wanted}`"),
                        format!(
                            "Snapshots of {id}: {}. Only the last {MAX_SNAPSHOTS} are kept.",
                            kept.join(", ")
                        ),
                    ));
                };
                // First, for it may be refused, as after a change of tick rate, and then changes
                // nothing. A snapshot from before the session had physics empties it: a body that
                // stayed would be the next one's that has its entity.
                if let Some(now) = session.world.resource_mut::<euc_physics::PhysicsWorld>() {
                    let refused =
                        |err: euc_physics::PhysicsError| ToolError::failed(err.to_string());
                    if let Some(snapshot) = &physics {
                        now.restore(snapshot).map_err(refused)?;
                    } else {
                        // The tools make no other kind; a netcode client's would not step alone.
                        if now.step_mode() != euc_physics::StepMode::Full {
                            return Err(ToolError::failed(
                                "the snapshot is from before the session's physics, which \
                                 something else steps",
                            ));
                        }
                        *now =
                            euc_physics::PhysicsWorld::new(now.desc().clone()).map_err(refused)?;
                    }
                }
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
            "session_observe" => {
                let id = args.required_str("session")?;
                let player = args.u64("player").unwrap_or(0);
                let player = u8::try_from(player)
                    .map_err(|_| ToolError::invalid("/player", "expected 0 to 255"))?;
                let radius = args.f64("radius").unwrap_or(OBSERVE_RADIUS_M);
                if radius.is_nan() || radius <= 0.0 {
                    return Err(ToolError::invalid(
                        "/radius",
                        "expected a positive distance",
                    ));
                }
                let limit = args.u64("limit").unwrap_or(OBSERVE_LIMIT).min(OBSERVE_MAX) as usize;
                let oracle = args.bool("oracle").unwrap_or(false);
                let session = sessions.session(id)?;
                observe(&session.world, session.tick, player, radius, limit, oracle)?
            }
            "session_set" => {
                let id = args.required_str("session")?;
                let key = args.required_str("key")?;
                let value = args.0.get("value").cloned().unwrap_or_default();
                let catalogue = sessions.catalogue();
                let session = sessions.session(id)?;
                let value = SettingValue::from_json(&value).ok_or_else(|| {
                    ToolError::invalid("/value", "expected a boolean, a number or a string")
                })?;
                // The key's own problems point at it; a value its setting refuses points at
                // the value.
                let pointer = match catalogue.setting(key) {
                    Some(setting) if setting.scope == Scope::Session && setting.live => "/value",
                    _ => "/key",
                };
                session
                    .settings
                    .set(&catalogue, key, value)
                    .map_err(|message| ToolError::invalid(pointer, format!("`{key}` {message}")))?;
                json!({
                    "session": id,
                    "key": key,
                    "value": session.settings.get(key).map(SettingValue::to_json),
                    "settings": values_json(session.settings.values())
                })
            }
            "session_get" => {
                let id = args.required_str("session")?;
                let session = sessions.session(id)?;
                json!({ "session": id, "settings": values_json(session.settings.values()) })
            }
            "session_close" => {
                let id = args.required_str("session")?;
                sessions.session(id)?;
                sessions.open.remove(id);
                let open = sessions.open_ids();
                json!({ "closed": id, "open": open })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

/// The `settings` argument of `session_open`.
fn settings_arg() -> Value {
    json!({
        "type": "object",
        "description": "`Session` settings for this session, by key, such as `{\"net.lag_ms\": 80}`. Never saved.",
        "additionalProperties": { "type": ["boolean", "number", "string"] }
    })
}

/// Checks `session_open`'s `settings` against `catalogue` (REFL-10's checks). Every refused key
/// is named; the first one's is the error's pointer.
fn session_values(
    catalogue: &Catalogue,
    settings: Option<&Value>,
) -> Result<SessionValues, ToolError> {
    let Some(settings) = settings else {
        return Ok(SessionValues::new());
    };
    let Some(map) = settings.as_object() else {
        return Err(ToolError::invalid(
            "/settings",
            "expected an object of setting keys",
        ));
    };
    let mut values = Values::new();
    for (key, value) in map {
        let Some(value) = SettingValue::from_json(value) else {
            return Err(ToolError::invalid(
                format!("/settings/{}", pointer_token(key)),
                "expected a boolean, a number or a string",
            ));
        };
        values.set(key.clone(), value);
    }
    SessionValues::from_values(catalogue, &values).map_err(|problems| {
        let first = problems
            .first()
            .and_then(|problem| problem.key.as_deref())
            .map_or_else(
                || "/settings".to_string(),
                |key| format!("/settings/{}", pointer_token(key)),
            );
        let message = problems
            .iter()
            .map(|problem| {
                format!(
                    "`{}` {}",
                    problem.key.as_deref().unwrap_or_default(),
                    problem.message
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        ToolError::invalid(first, message)
    })
}

/// A JSON Pointer reference token for `key` (RFC 6901).
fn pointer_token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn values_json(values: &Values) -> Value {
    values
        .iter()
        .map(|(key, value)| (key.clone(), value.to_json()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// What `session_run_until` watches: one entity's component value, or a part of it.
struct Condition {
    entity: euc_ecs::Entity,
    component: String,
    pointer: String,
    equals: Option<Value>,
    above: Option<f64>,
    below: Option<f64>,
}

impl Condition {
    /// Reads `until`, resolving its component before anything runs (ECS-22): a sandbox
    /// component's name or unique alias, else a reflected component's path or unique short
    /// name. An unknown or ambiguous name is refused.
    fn parse(
        until: &Value,
        components: &[ComponentType],
        world: &World,
    ) -> Result<Self, ToolError> {
        let id = until["entity"].as_str().unwrap_or_default();
        let entity = euc_ecs::Entity::from_agent_id(id)
            .filter(|entity| world.is_alive(*entity))
            .ok_or_else(|| {
                ToolError::not_found(
                    format!("entity `{id}`"),
                    "Call ecs_query to list the session's entities.",
                )
            })?;
        let name = until["component"].as_str().unwrap_or_default();
        let component = match ComponentType::find(components, name) {
            Ok(kind) => kind.name.to_string(),
            Err(euc_reflect::NameError::Unknown(_)) => world
                .reflected_path(name)
                .map_err(|err| ToolError::invalid("/until/component", err.to_string()))?
                .to_string(),
            Err(err) => return Err(ToolError::invalid("/until/component", err.to_string())),
        };
        let condition = Self {
            entity,
            component,
            pointer: until["pointer"].as_str().unwrap_or_default().to_string(),
            equals: until.get("equals").cloned(),
            above: until["above"].as_f64(),
            below: until["below"].as_f64(),
        };
        if condition.equals.is_none() && condition.above.is_none() && condition.below.is_none() {
            return Err(ToolError::invalid(
                "/until",
                "say what to wait for: `equals`, `above` or `below`",
            ));
        }
        Ok(condition)
    }

    /// The watched value now; `None` when the entity or component is gone.
    fn read(&self, components: &[ComponentType], world: &World) -> Option<Value> {
        let whole = match components.iter().find(|c| c.name == self.component) {
            Some(kind) => kind.get_json(world, self.entity)?,
            None => euc_reflect::patch::to_json(
                &world
                    .get_value(self.entity, &self.component)
                    .ok()
                    .flatten()?,
            ),
        };
        whole.pointer(&self.pointer).cloned()
    }

    fn met(&self, value: Option<&Value>) -> bool {
        let Some(value) = value else {
            return false;
        };
        let number = value.as_f64();
        self.equals.as_ref().is_none_or(|want| want == value)
            && self
                .above
                .is_none_or(|limit| number.is_some_and(|n| n > limit))
            && self
                .below
                .is_none_or(|limit| number.is_some_and(|n| n < limit))
    }
}

/// The `ecs_*` surface over these sessions: `euc_ecs`'s [`euc_ecs::EcsSurface`] (ECS-15), given
/// the sessions' component types. This crate only registers it.
pub struct EcsSurface(pub SharedSessions);

impl EcsSurface {
    fn surface(&self) -> euc_ecs::EcsSurface {
        let components = lock(&self.0).components.clone();
        euc_ecs::EcsSurface::new(self.0.clone(), components).max_entities(MAX_ENTITIES)
    }
}

impl AgentSurface for EcsSurface {
    fn namespace(&self) -> &'static str {
        self.surface().namespace()
    }

    fn summary(&self) -> &'static str {
        self.surface().summary()
    }

    fn tools(&self) -> Vec<ToolDesc> {
        self.surface().tools()
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        self.surface().call(tool, args, ctx)
    }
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

    /// MCP-26: a session's parts are dropped with it on `session_close`.
    #[test]
    fn a_part_drops_with_its_session() {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let part = Arc::new(7u32);
        let access: Arc<dyn SessionAccess> = sessions;
        access
            .with_session("s1", |session| {
                session.insert_part(Box::new(part.clone()));
                Ok(())
            })
            .unwrap();
        assert_eq!(Arc::strong_count(&part), 2);
        call(&mut registry, "session_close", json!({ "session": "s1" })).unwrap();
        assert_eq!(
            Arc::strong_count(&part),
            1,
            "the session's copy was dropped"
        );
    }

    /// MCP-26: `ids` inside `with_session` fails at once with a named message, not a hang.
    #[test]
    #[should_panic(expected = "SessionAccess::ids called inside with_session")]
    fn ids_inside_with_session_fails_fast() {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let access: Arc<dyn SessionAccess> = sessions;
        let inner = access.clone();
        let _ = access.with_session("s1", |_| Ok(inner.ids()));
    }

    /// GAME-29: a session world has no frame driver, so it presents cameras once a tick and
    /// its state hashes cannot see frame times.
    #[test]
    fn a_session_world_is_on_tick_presentation() {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let access: Arc<dyn SessionAccess> = sessions;
        let frame = access
            .with_session("s1", |session| {
                session.step_ticks(4);
                let world = session.get::<World>().expect("the world is a part");
                Ok(world
                    .resource::<euc_gameplay::CameraPresentation>()
                    .is_some_and(|p| *p == euc_gameplay::CameraPresentation::Frame))
            })
            .unwrap();
        assert!(!frame);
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
        // Results key the type by its path; `Health` is its unique alias (ECS-22).
        assert_eq!(
            spawned["components"][HEALTH],
            json!({ "current": 3, "regen": 0.5 })
        );
        let set = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": entity, "component": "Health", "value": { "current": 7 } }),
        )
        .unwrap();
        assert_eq!(
            set["components"][HEALTH],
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
        assert_eq!(found["entities"][0]["components"][HEALTH]["current"], 7);
        // `session_run_until` takes the alias or the path.
        for component in ["Health", HEALTH] {
            let until = call(
                &mut registry,
                "session_run_until",
                json!({ "session": "s1", "max_ticks": 2, "until": {
                    "entity": entity, "component": component, "pointer": "/current", "equals": 7
                }}),
            )
            .unwrap();
            assert_eq!(until["value"], 7, "{until}");
        }
    }

    const HEALTH: &str = "euc_engine_mcp::sessions::tests::Health";

    mod other {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        pub struct Health {
            pub current: i32,
        }
        impl euc_ecs::Component for Health {}
    }

    #[test]
    fn run_until_refuses_unknown_and_ambiguous_components() {
        let sessions = Sessions::new(
            vec![
                ComponentType::reflect::<Health>(),
                ComponentType::reflect::<other::Health>(),
            ],
            Vec::new(),
        );
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(EcsSurface(sessions)).unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        let spawned = call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap();
        let entity = spawned["entity"].as_str().unwrap().to_string();
        let run = |registry: &mut Registry, component: &str| {
            call(
                registry,
                "session_run_until",
                json!({ "session": "s1", "max_ticks": 50, "until": {
                    "entity": entity, "component": component, "pointer": "/current", "equals": 1
                }}),
            )
        };
        let unknown = run(&mut registry, "Mana").unwrap_err().to_string();
        assert!(unknown.contains("Mana"), "{unknown}");
        let ambiguous = run(&mut registry, "Health").unwrap_err().to_string();
        assert!(
            ambiguous.contains(HEALTH)
                && ambiguous.contains("euc_engine_mcp::sessions::tests::other::Health"),
            "{ambiguous}"
        );
        // Refused before running: the tick did not move.
        let ok = run(&mut registry, HEALTH).unwrap();
        assert_eq!(ok["ticks_run"], 50);
        assert_eq!(ok["tick"], 50);
    }

    #[test]
    fn a_moving_entity_steps_snapshots_and_restores() {
        let mut registry = registry();
        let open = call(&mut registry, "session_open", json!({})).unwrap();
        assert_eq!(open["session"], "s1");
        assert_eq!(open["systems"], json!(["pawn_move", "motion"]));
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
        assert_eq!(schedule["systems"][1]["writes"], json!(["Transform"]));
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
    /// A transport module with a `restart` session setting, a live one and one not built yet.
    pub(crate) const NET_SETTINGS: &str = r#"(
    module: "transport",
    prefixes: ["net."],
    settings: [
        (key: "net.dev_tokens", name: "Dev tokens", help: "Accepts dev connect tokens.", kind: Toggle, default: false, scope: Session, restart: true, phase: 3, live: true, spec: "What to build"),
        (key: "net.lag_ms", name: "Added lag", help: "Delays every packet.", kind: Int(min: 0, max: 500), default: 0, unit: "ms", scope: Session, phase: 3, live: true, spec: "What to build"),
        (key: "net.later", name: "Later", help: "Not read yet.", kind: Toggle, default: false, scope: Session, phase: 6, spec: "What to build"),
        (key: "net.port", name: "Port", help: "The server's port.", kind: Int(min: 1, max: 65535), default: 7777, scope: Project, phase: 3, live: true, spec: "What to build"),
    ],
)"#;

    fn settings_registry() -> (Registry, SharedSessions) {
        let sessions = Sessions::sandbox();
        sessions.set_catalogue(Catalogue::new(vec![
            euc_reflect::settings::ModuleSettings::from_ron(NET_SETTINGS).unwrap(),
        ]));
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        (registry, sessions)
    }

    #[test]
    fn a_session_opens_with_settings_and_reads_them_back() {
        let (mut registry, sessions) = settings_registry();
        let opened = call(
            &mut registry,
            "session_open",
            json!({ "settings": { "net.dev_tokens": true, "net.lag_ms": 80 } }),
        )
        .unwrap();
        let expected = json!({ "net.dev_tokens": true, "net.lag_ms": 80 });
        assert_eq!(opened["settings"], expected);
        let got = call(&mut registry, "session_get", json!({ "session": "s1" })).unwrap();
        assert_eq!(got["settings"], expected);

        let set = call(
            &mut registry,
            "session_set",
            json!({ "session": "s1", "key": "net.lag_ms", "value": 120 }),
        )
        .unwrap();
        assert_eq!(set["value"], 120);
        let got = call(&mut registry, "session_get", json!({ "session": "s1" })).unwrap();
        assert_eq!(got["settings"]["net.lag_ms"], 120);

        // A module's surface reads them as a part of the session.
        let access: Arc<dyn SessionAccess> = sessions;
        let lag = access
            .with_session("s1", |session| {
                Ok(session
                    .get::<SessionValues>()
                    .and_then(|values| values.get("net.lag_ms").cloned()))
            })
            .unwrap();
        assert_eq!(lag, Some(SettingValue::Int(120)));

        // A session opened without settings has none.
        let plain = call(&mut registry, "session_open", json!({})).unwrap();
        assert_eq!(plain["settings"], json!({}));
    }

    /// KERN-23: a session's kernel boots from its settings.
    #[test]
    fn a_session_runs_its_jobs_in_the_mode_its_settings_pick() {
        let sessions = Sessions::sandbox();
        sessions.set_catalogue(Catalogue::new(vec![
            euc_reflect::settings::ModuleSettings::from_ron(euc_kernel::KERNEL_SETTINGS).unwrap(),
        ]));
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        call(
            &mut registry,
            "session_open",
            json!({ "settings": { "kernel.deterministic": true } }),
        )
        .unwrap();
        call(
            &mut registry,
            "session_open",
            json!({ "settings": { "kernel.shuffle_seed": 9 } }),
        )
        .unwrap();
        call(
            &mut registry,
            "session_open",
            json!({ "settings": { "kernel.deterministic": false } }),
        )
        .unwrap();
        let mut store = lock(&sessions);
        // A session's world pool is deterministic whatever `kernel.deterministic` says, since a
        // session's state must not depend on threads (`SessionKernel::from_desc`). So `true` and
        // `false` cannot be told apart here, by design (review N6): this checks that the key is
        // taken as a session value and that both give spawn order. `kernel.deterministic`'s
        // effect on a game's own pool is `euc_kernel`'s `session_values_pick_the_job_mode`.
        let spawn_order = euc_kernel::JobMode::Deterministic {
            single_thread: true,
        };
        assert_eq!(store.session("s1").unwrap().kernel.jobs.mode(), spawn_order);
        assert_eq!(store.session("s3").unwrap().kernel.jobs.mode(), spawn_order);
        let shuffled = store.session("s2").unwrap();
        assert_eq!(
            shuffled.kernel.jobs.mode(),
            euc_kernel::JobMode::Shuffle { seed: 9 }
        );
        assert_eq!(shuffled.kernel.app.clock().tick_rate(), TICK_HZ);
    }

    #[test]
    fn session_open_refuses_keys_the_session_cannot_take() {
        let (mut registry, _) = settings_registry();
        for (settings, pointer, words) in [
            (
                json!({ "net.missing": 1 }),
                "/settings/net.missing",
                "no module declares",
            ),
            (
                json!({ "net.port": 9000 }),
                "/settings/net.port",
                "not a session one",
            ),
            (
                json!({ "net.later": true }),
                "/settings/net.later",
                "not built yet",
            ),
            (json!({ "net.lag_ms": 900 }), "/settings/net.lag_ms", "500"),
            (
                json!({ "net.lag_ms": [1] }),
                "/settings/net.lag_ms",
                "expected a boolean",
            ),
        ] {
            let err = call(
                &mut registry,
                "session_open",
                json!({ "settings": settings }),
            )
            .unwrap_err();
            match &err {
                ToolError::InvalidInput {
                    pointer: at,
                    message,
                } => {
                    assert_eq!(at, pointer, "{err}");
                    assert!(message.contains(words), "{err}");
                }
                other => panic!("{other}"),
            }
        }
        // Nothing opened.
        let open = call(&mut registry, "session_open", json!({})).unwrap();
        assert_eq!(open["session"], "s1");
    }

    #[test]
    fn a_restart_setting_is_fixed_once_the_session_opens() {
        let (mut registry, _) = settings_registry();
        call(
            &mut registry,
            "session_open",
            json!({ "settings": { "net.dev_tokens": true } }),
        )
        .unwrap();
        let set = |registry: &mut Registry, key: &str, value: Value| {
            call(
                registry,
                "session_set",
                json!({ "session": "s1", "key": key, "value": value }),
            )
        };
        let err = set(&mut registry, "net.dev_tokens", json!(false)).unwrap_err();
        assert!(
            err.to_string()
                .contains("`net.dev_tokens` is fixed when the session opens"),
            "{err}"
        );
        // The value it opened with still sets; one it never had is refused, default or not.
        set(&mut registry, "net.dev_tokens", json!(true)).unwrap();
        let err = set(&mut registry, "net.later", json!(true)).unwrap_err();
        assert!(err.to_string().contains("not built yet"), "{err}");
        let err = set(&mut registry, "net.port", json!(9000)).unwrap_err();
        assert!(
            matches!(&err, ToolError::InvalidInput { pointer, .. } if pointer == "/key"),
            "{err}"
        );
        let err = set(&mut registry, "net.lag_ms", json!(-1)).unwrap_err();
        assert!(
            matches!(&err, ToolError::InvalidInput { pointer, .. } if pointer == "/value"),
            "{err}"
        );
        let got = call(&mut registry, "session_get", json!({ "session": "s1" })).unwrap();
        assert_eq!(got["settings"], json!({ "net.dev_tokens": true }));
    }
}
