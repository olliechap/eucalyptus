//! SCRIPT-19: `script_call` calls a `#[script_api(call)]` function registered in a headless
//! session's registry, with JSON arguments built by each parameter's type and the session's
//! `World` lent as context, through a registry as a host does.

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_agent_surface::session::{SessionAccess, SessionMut};
use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_ecs::{Resource, World, WorldDesc};
use euc_reflect::settings::{Catalogue, ModuleSettings, SessionValues, SettingValue};
use euc_reflect::{fn_info, Reflect, TypeRegistry};
use euc_script::ScriptSurface;
use serde_json::{json, Value};

/// A resource the fixtures keep a running total in.
#[derive(Debug, Default)]
pub struct Total(pub i64);
impl Resource for Total {}

#[derive(Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(path = "fixture::Pair")]
pub struct Pair {
    pub a: i32,
    pub b: f32,
}

#[derive(Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(path = "fixture::Mode")]
pub enum Mode {
    #[default]
    Off,
    Scale {
        by: f32,
    },
}

#[derive(Debug)]
pub struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("refused by the fixture")
    }
}

pub mod ops {
    use super::*;

    /// Adds `n` to the world's total and returns the new total.
    #[euc_reflect::script_api(call, path = "fixture::add", stability = "stable", since = "1.0")]
    pub fn add(#[script_api(context)] world: &mut World, n: i64) -> i64 {
        if world.resource::<Total>().is_none() {
            world.insert_resource(Total::default());
        }
        let total = world.resource_mut::<Total>().expect("inserted above");
        total.0 += n;
        total.0
    }

    /// A struct and an enum in, a struct out.
    #[euc_reflect::script_api(call, path = "fixture::apply")]
    pub fn apply(pair: Pair, mode: Mode, label: Option<String>) -> Pair {
        let by = match mode {
            Mode::Off => 1.0,
            Mode::Scale { by } => by,
        };
        let a = pair.a + label.map_or(0, |l| l.len() as i32);
        Pair { a, b: pair.b * by }
    }

    #[euc_reflect::script_api(call, path = "fixture::checked")]
    pub fn checked(ok: bool) -> Result<i32, Refused> {
        if ok {
            Ok(7)
        } else {
            Err(Refused)
        }
    }

    #[euc_reflect::script_api(call, path = "fixture::secret", stability = "internal")]
    pub fn secret(#[script_api(context)] world: &World) -> bool {
        world.resource::<Total>().is_some()
    }

    #[euc_reflect::script_api(path = "fixture::listed")]
    pub fn listed(v: i32) -> i32 {
        v
    }
}

fn registry() -> TypeRegistry {
    let mut r = TypeRegistry::new();
    for info in [
        fn_info!(ops::add),
        fn_info!(ops::apply),
        fn_info!(ops::checked),
        fn_info!(ops::secret),
        fn_info!(ops::listed),
    ] {
        r.register_fn(info).unwrap();
    }
    r
}

struct Session {
    id: String,
    parts: BTreeMap<TypeId, Box<dyn Any + Send>>,
}

impl SessionMut for Session {
    fn id(&self) -> &str {
        &self.id
    }
    fn tick(&self) -> u64 {
        0
    }
    fn tick_rate(&self) -> u32 {
        60
    }
    fn step_ticks(&mut self, _: u64) {}
    fn step_frame(&mut self, _: f64) -> u64 {
        0
    }
    fn set_tick_rate(&mut self, _: u32) -> Result<(), ToolError> {
        Ok(())
    }
    fn state_hash(&self) -> Result<String, ToolError> {
        Ok(String::new())
    }
    fn part(&self, ty: TypeId) -> Option<&dyn Any> {
        self.parts.get(&ty).map(|p| &**p as &dyn Any)
    }
    fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any> {
        self.parts.get_mut(&ty).map(|p| &mut **p as &mut dyn Any)
    }
    fn insert_part(&mut self, part: Box<dyn Any + Send>) {
        self.parts.insert((*part).type_id(), part);
    }
}

struct Host(Mutex<BTreeMap<String, Session>>);

impl SessionAccess for Host {
    fn ids(&self) -> Vec<String> {
        self.0.lock().unwrap().keys().cloned().collect()
    }
    fn with_session_dyn(
        &self,
        id: &str,
        f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
    ) -> Result<(), ToolError> {
        let mut open = self.0.lock().unwrap();
        let session = open
            .get_mut(id)
            .ok_or_else(|| ToolError::not_found(format!("session `{id}`"), "open one"))?;
        f(session)
    }
}

/// Sessions `s1` and `s2`, each with a world; `s2` allows Internal functions.
fn host() -> Arc<Host> {
    let catalogue = Catalogue::new(vec![ModuleSettings::from_ron(include_str!(
        "../../../../../docs/game-engine/modules/gameplay/scripting.settings.ron"
    ))
    .unwrap()]);
    let mut open = BTreeMap::new();
    for (id, internal) in [("s1", false), ("s2", true)] {
        let mut session = Session {
            id: id.into(),
            parts: BTreeMap::new(),
        };
        session.insert_part(Box::new(World::new(WorldDesc::default())));
        let mut values = SessionValues::new();
        values
            .set(
                &catalogue,
                "script.call.allow_internal",
                SettingValue::Bool(internal),
            )
            .unwrap();
        session.insert_part(Box::new(values));
        open.insert(id.to_string(), session);
    }
    Arc::new(Host(Mutex::new(open)))
}

fn surface_registry(host: Arc<Host>, grants: Grants) -> Registry {
    let root = std::env::temp_dir();
    let mut reg = Registry::new(grants);
    reg.register(ScriptSurface::new(&root).with_call_tool(host, Arc::new(registry())))
        .unwrap();
    reg
}

fn call(reg: &mut Registry, args: Value) -> Result<Value, ToolError> {
    reg.call("script_call", &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn a_call_reaches_the_session_world_by_path_name_or_id() {
    let host = host();
    let mut reg = surface_registry(host.clone(), Grants::all());
    let first = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::add", "args": { "n": 5 } }),
    )
    .unwrap();
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["result"], 5);
    assert_eq!(first["signature"], "fixture::add(n: i64) -> i64");
    // A unique last segment names it too, and an array gives the arguments in order.
    let second = call(
        &mut reg,
        json!({ "session": "s1", "function": "add", "args": [3] }),
    )
    .unwrap();
    assert_eq!(second["result"], 8);
    // By id, as schema_read lists it.
    let id = first["id"].as_str().unwrap().to_string();
    let third = call(
        &mut reg,
        json!({ "session": "s1", "id": id, "args": { "n": 1 } }),
    )
    .unwrap();
    assert_eq!(third["result"], 9);
    // The world is the session's own: s2 has its own total.
    let other = call(
        &mut reg,
        json!({ "session": "s2", "function": "fixture::add", "args": { "n": 2 } }),
    )
    .unwrap();
    assert_eq!(other["result"], 2);
    let s1 = (&*host as &dyn SessionAccess)
        .with_session("s1", |s| {
            Ok(s.get::<World>().unwrap().resource::<Total>().unwrap().0)
        })
        .unwrap();
    assert_eq!(s1, 9);
}

#[test]
fn arguments_are_built_by_each_parameter_s_type() {
    let mut reg = surface_registry(host(), Grants::all());
    let out = call(
        &mut reg,
        json!({
            "session": "s1",
            "function": "fixture::apply",
            "args": {
                "pair": { "a": 1, "b": 1.5 },
                "mode": { "variant": "Scale", "payload": { "by": 2.0 } },
                "label": "abc"
            }
        }),
    )
    .unwrap();
    assert_eq!(out["ok"], true, "{out}");
    assert_eq!(out["result"], json!({ "a": 4, "b": 3.0 }));
    // A unit variant by name; a missing option is `None`.
    let plain = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::apply", "args": { "pair": [2, 0.5], "mode": "Off" } }),
    )
    .unwrap();
    assert_eq!(plain["result"], json!({ "a": 2, "b": 0.5 }));
    // Refusals name the argument.
    for (args, pointer) in [
        (json!({ "pair": { "a": 1 }, "mode": "Off" }), "/args/pair/b"),
        (
            json!({ "pair": { "a": 1, "b": 1, "c": 2 }, "mode": "Off" }),
            "/args/pair/c",
        ),
        (
            json!({ "pair": { "a": 1.5, "b": 1 }, "mode": "Off" }),
            "/args/pair/a",
        ),
        (
            json!({ "pair": { "a": 1, "b": 1 }, "mode": "Loud" }),
            "/args/mode",
        ),
        (json!({ "pair": { "a": 1, "b": 1 } }), "/args/mode"),
        (
            json!({ "pair": { "a": 1, "b": 1 }, "mode": "Off", "x": 1 }),
            "/args/x",
        ),
    ] {
        let err = call(
            &mut reg,
            json!({ "session": "s1", "function": "fixture::apply", "args": args }),
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains(pointer), "{pointer}: {text}");
    }
}

#[test]
fn a_function_s_own_error_comes_back_as_the_call_error() {
    let mut reg = surface_registry(host(), Grants::all());
    let ok = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::checked", "args": { "ok": true } }),
    )
    .unwrap();
    assert_eq!(ok["result"], 7);
    let failed = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::checked", "args": { "ok": false } }),
    )
    .unwrap();
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"]["kind"], "Failed");
    assert!(
        failed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("refused by the fixture"),
        "{failed}"
    );
}

#[test]
fn only_callable_functions_and_internal_ones_only_where_the_session_allows() {
    let mut reg = surface_registry(host(), Grants::all());
    let listed = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::listed", "args": [1] }),
    )
    .unwrap_err();
    assert!(listed.to_string().contains("script_api(call)"), "{listed}");
    let refused = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::secret" }),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("script.call.allow_internal"),
        "{refused}"
    );
    let allowed = call(
        &mut reg,
        json!({ "session": "s2", "function": "fixture::secret" }),
    )
    .unwrap();
    assert_eq!(allowed["result"], false);
    // Unknown names, sessions, and both or neither of function and id.
    assert!(call(&mut reg, json!({ "session": "s1", "function": "nope" })).is_err());
    assert!(call(&mut reg, json!({ "session": "s9", "function": "add" })).is_err());
    assert!(call(&mut reg, json!({ "session": "s1" })).is_err());
    assert!(call(
        &mut reg,
        json!({ "session": "s1", "function": "add", "id": "00" })
    )
    .is_err());
}

#[test]
fn script_call_needs_world_write_and_is_offered_only_when_asked_for() {
    let mut reg = surface_registry(host(), Grants::only([Permission::AssetRead]));
    assert!(call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::add", "args": [1] })
    )
    .is_err());
    use euc_agent_surface::AgentSurface;
    let plain = ScriptSurface::new(&std::env::temp_dir());
    assert!(plain.tools().iter().all(|t| t.name != "script_call"));
}

#[test]
fn a_session_s_own_registry_wins() {
    let host = host();
    let mut own = TypeRegistry::new();
    own.register_fn(fn_info!(ops::checked)).unwrap();
    (&*host as &dyn SessionAccess)
        .with_session("s1", |s| {
            s.insert_part(Box::new(Arc::new(own)));
            Ok(())
        })
        .unwrap();
    let mut reg = surface_registry(host, Grants::all());
    assert!(call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::add", "args": [1] })
    )
    .is_err());
    let ok = call(
        &mut reg,
        json!({ "session": "s1", "function": "fixture::checked", "args": [true] }),
    )
    .unwrap();
    assert_eq!(ok["result"], 7);
    let other = call(
        &mut reg,
        json!({ "session": "s2", "function": "fixture::add", "args": [1] }),
    )
    .unwrap();
    assert_eq!(other["result"], 1);
}
