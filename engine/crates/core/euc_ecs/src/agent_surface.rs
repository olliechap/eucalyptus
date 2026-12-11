//! `ecs_*`: entities and components inside a headless session's world, as an agent surface
//! (ECS-15), built with the `tools` feature.
//!
//! The tools reach a session's [`World`] through the host's [`SessionAccess`] (MCP-15); the host
//! (`euc_engine_mcp`) opens the sessions, registers each [`ComponentType`] with their worlds, and
//! only registers this surface with the same types.

use std::sync::Arc;

use crate::{Component, Entity, World};
use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_reflect::{FromReflect, TypeInfo, TypeKind, Value as RValue};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

/// The sandbox's default cap on live entities in a session's world, past which `ecs_spawn`
/// refuses. A host sets its own with [`EcsSurface::max_entities`].
const DEFAULT_AGENT_ENTITY_CAP: usize = 10_000;

/// A component type agents read and write by name, as JSON.
#[derive(Clone)]
pub struct ComponentType {
    /// The name tools key it by: the given name, or a reflected type's path (ECS-22).
    pub name: &'static str,
    /// A reflected type's short name, which tools also accept while no other entry has it.
    alias: Option<&'static str>,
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
            alias: None,
            schema,
            register: register::<T>,
            insert: insert::<T>,
            get: get::<T>,
        }
    }

    /// Registers the type with `world`, as every new session's world does.
    pub fn register(&self, world: &mut World) {
        (self.register)(world, self.name);
    }

    /// The component on `entity` as JSON, when it has one.
    pub fn get_json(&self, world: &World, entity: Entity) -> Option<Value> {
        (self.get)(world, entity)
    }

    /// The entry of `types` that `name` names, as the `ecs_*` tools resolve it: an entry's name
    /// exactly, else [`euc_reflect::resolve_name`] over the reflected entries' paths, so a
    /// reflected entry's short name works while no other reflected entry has it (ECS-22).
    pub fn find<'a>(
        types: &'a [ComponentType],
        name: &str,
    ) -> Result<&'a ComponentType, euc_reflect::NameError> {
        if let Some(kind) = types.iter().find(|kind| kind.name == name) {
            return Ok(kind);
        }
        let reflected = types.iter().filter(|kind| kind.alias.is_some());
        let path = euc_reflect::resolve_name(name, reflected.map(|kind| kind.name))?;
        Ok(types
            .iter()
            .find(|kind| kind.name == path)
            .expect("resolve_name returns an entry's name"))
    }
}

impl ComponentType {
    /// `T` derives `Reflect`: the world reads and writes it as a reflected value under its type
    /// path (ECS-07, ECS-22), and agents see that value as JSON. Tools key it by the path and
    /// also accept its short name while no other entry of the surface has that name.
    pub fn reflect<T: Component + FromReflect>() -> Self {
        let info = T::type_info();
        let short = info.short_name();
        Self {
            name: info.path,
            alias: (short != info.path).then_some(short),
            schema: info.json_schema(),
            register: |world, _| world.register_reflect::<T>(),
            insert: insert_reflect::<T>,
            get: |world, entity| {
                world
                    .get_value(entity, T::type_info().path)
                    .ok()
                    .flatten()
                    .map(|value| euc_reflect::patch::to_json(&value))
            },
        }
    }
}

fn insert_reflect<T: Component + FromReflect>(
    world: &mut World,
    entity: Entity,
    json: Value,
) -> Result<(), String> {
    let info = T::type_info();
    // The current value gives every number its width; a new component falls back to the
    // field types the type info names.
    let like = world
        .get_value(entity, info.path)
        .map_err(|err| err.to_string())?
        .or_else(|| template(info));
    let value = from_json(&json, like.as_ref())?;
    world
        .set_value(entity, info.path, &value)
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
        "i8" | "i16" | "i32" => RValue::I32(0),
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

/// Spawns, edits, queries and despawns entities in a session's world.
pub struct EcsSurface {
    sessions: Arc<dyn SessionAccess>,
    components: Arc<[ComponentType]>,
    max_entities: usize,
}

impl EcsSurface {
    /// The tools over `sessions`, whose worlds have every type in `components` registered.
    pub fn new(sessions: Arc<dyn SessionAccess>, components: Arc<[ComponentType]>) -> Self {
        Self {
            sessions,
            components,
            max_entities: DEFAULT_AGENT_ENTITY_CAP,
        }
    }

    /// Caps live entities in a session's world: `ecs_spawn` refuses past `n`.
    pub fn max_entities(mut self, n: usize) -> Self {
        self.max_entities = n;
        self
    }
}

impl AgentSurface for EcsSurface {
    fn namespace(&self) -> &'static str {
        "ecs"
    }

    fn summary(&self) -> &'static str {
        "Entities and components inside a session's world, and its system schedule."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        // Every entry's name, then each unambiguous alias with its entry's schema (ECS-22).
        let aliases = aliases(&self.components);
        let names: Vec<&str> = self
            .components
            .iter()
            .map(|c| c.name)
            .chain(aliases.iter().map(|(alias, _)| *alias))
            .collect();
        let mut by_name = serde_json::Map::new();
        for component in self.components.iter() {
            by_name.insert(component.name.to_string(), component.schema.clone());
        }
        for (alias, at) in &aliases {
            by_name.insert(alias.to_string(), self.components[*at].schema.clone());
        }
        let entity = json!({ "type": "string", "description": "An entity id such as `0v1`." });
        vec![
            ToolDesc::new(
                "ecs_spawn",
                "Spawn an entity",
                "Spawns an entity in a session, with optional components given by name. Returns its id.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"components": {"type": "object"}, "entity": {"type": "string"}}, "required": ["components", "entity"]}))
            .example("An empty entity", serde_json::json!({"session": "s1"}))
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
            .example("Rename an entity", serde_json::json!({"session": "s1", "entity": "0v1", "component": "Name", "value": "crate"}))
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
            .example("Remove an entity", serde_json::json!({"session": "s1", "entity": "0v1"}))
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
            .output(serde_json::json!({"type": "object", "properties": {"entities": {"type": "array"}, "session": {"type": "string"}, "tick": {"type": "integer"}, "total": {"type": "integer"}}, "required": ["entities", "session", "tick", "total"]}))
            .example("Every entity", serde_json::json!({"session": "s1"}))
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
                "Returns the session's tick systems with what each reads and writes and the sets each is in, the conflict-free waves they run in, the pairs that conflict, the ambiguities (conflicting pairs that nothing orders, so plugin order decides; a system that takes the whole world is judged by its declared reads and writes), the ordering anchors that name nothing, and the order cycles.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {
                "ambiguities": {"type": "array", "items": {"type": "object", "properties": {"first": {"type": "string"}, "on": {"type": "array", "items": {"type": "string"}}, "second": {"type": "string"}}, "required": ["first", "on", "second"]}},
                "conflicts": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}},
                "cycles": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}},
                "systems": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "reads": {"type": "array", "items": {"type": "string"}}, "sets": {"type": "array", "items": {"type": "string"}}, "writes": {"type": "array", "items": {"type": "string"}}}}},
                "unresolved": {"type": "array", "items": {"type": "object", "properties": {"from": {"type": "string"}, "set": {"type": "string"}, "system": {"type": "string"}}, "required": ["from"]}},
                "waves": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}}
            }, "required": ["ambiguities", "conflicts", "cycles", "systems", "unresolved", "waves"]}))
            .example("The system schedule", serde_json::json!({"session": "s1"}))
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
        let id = args.required_str("session")?;
        let types = &*self.components;
        let max_entities = self.max_entities;
        let value = self.sessions.with_session(id, |session| {
            let tick = session.tick();
            let world = session.require_mut::<World>("the world", "Reopen the session.")?;
            run(tool, &args, id, tick, types, max_entities, world)
        })?;
        Ok(value.into())
    }
}

/// Runs `tool` on a session's world.
fn run(
    tool: &str,
    args: &Args<'_>,
    id: &str,
    tick: u64,
    types: &[ComponentType],
    max_entities: usize,
    world: &mut World,
) -> Result<Value, ToolError> {
    let value = match tool {
        "ecs_spawn" => {
            if world.alive_count() >= max_entities {
                return Err(ToolError::failed(format!(
                    "a session holds at most {max_entities} entities"
                )));
            }
            let given = args
                .get("components")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let entity = world.spawn();
            for (name, value) in given {
                let kind = match find_kind(types, &name) {
                    Ok(kind) => kind,
                    Err(message) => {
                        let _ = world.despawn(entity);
                        return Err(ToolError::invalid(format!("/components/{name}"), message));
                    }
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
            let kind = find_kind(types, name)
                .map_err(|message| ToolError::invalid("/component", message))?;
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
            let mut with: Vec<&str> = Vec::new();
            for (at, name) in args
                .get("with")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .enumerate()
            {
                let kind = find_kind(types, name)
                    .map_err(|message| ToolError::invalid(format!("/with/{at}"), message))?;
                with.push(kind.name);
            }
            let limit = args.u64("limit").unwrap_or(50) as usize;
            let world = &*world;
            let matches: Vec<(Entity, Value)> = world
                .entities()
                .map(|entity| (entity, components_of(types, world, entity)))
                .filter(|(_, components)| with.iter().all(|name| components.get(*name).is_some()))
                .collect();
            let total = matches.len();
            let entities: Vec<Value> = matches
                    .into_iter()
                    .take(limit)
                    .map(|(entity, components)| json!({ "entity": entity_id(entity), "components": components }))
                    .collect();
            json!({ "session": id, "tick": tick, "total": total, "entities": entities })
        }
        "ecs_schedule" => serde_json::from_str(&world.system_graph_json())
            .map_err(|err| ToolError::failed(err.to_string()))?,
        _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
    };
    Ok(value)
}

/// Each alias that [`ComponentType::find`] resolves to its own entry, with that entry's index,
/// in entry order: the schema lists exactly what the handlers accept.
fn aliases(types: &[ComponentType]) -> Vec<(&'static str, usize)> {
    types
        .iter()
        .enumerate()
        .filter_map(|(at, kind)| kind.alias.map(|alias| (alias, at)))
        .filter(|(alias, at)| {
            ComponentType::find(types, alias).is_ok_and(|found| std::ptr::eq(found, &types[*at]))
        })
        .collect()
}

/// The entry `name` names ([`ComponentType::find`]), or why there is none.
fn find_kind<'a>(types: &'a [ComponentType], name: &str) -> Result<&'a ComponentType, String> {
    ComponentType::find(types, name).map_err(|err| match err {
        euc_reflect::NameError::Unknown(_) => "unknown component".to_string(),
        other => format!("{other}; name one by its path"),
    })
}

/// `"3v1"`: index 3, generation 1.
fn entity_id(entity: Entity) -> String {
    entity.agent_id()
}

fn parse_entity(world: &World, id: &str) -> Result<Entity, ToolError> {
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
    use crate::WorldDesc;
    use euc_agent_surface::session::SessionMut;
    use euc_agent_surface::{Grants, Registry};
    use euc_reflect::Reflect;
    use serde::Deserialize;
    use std::any::{Any, TypeId};
    use std::sync::Mutex;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Tag(String);
    impl Component for Tag {}

    #[derive(Clone, Debug, PartialEq, Reflect)]
    struct Health {
        current: i32,
        regen: f32,
    }
    impl Component for Health {}

    /// One session, `s1`, at tick 5: a host that is not `euc_engine_mcp`.
    struct Host(Mutex<World>);

    struct One<'a>(&'a mut World);

    impl SessionMut for One<'_> {
        fn id(&self) -> &str {
            "s1"
        }
        fn tick(&self) -> u64 {
            5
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
            (ty == TypeId::of::<World>()).then_some(&*self.0 as &dyn Any)
        }
        fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any> {
            (ty == TypeId::of::<World>()).then_some(&mut *self.0 as &mut dyn Any)
        }
        fn insert_part(&mut self, _: Box<dyn Any + Send>) {}
    }

    impl SessionAccess for Host {
        fn ids(&self) -> Vec<String> {
            vec!["s1".into()]
        }
        fn with_session_dyn(
            &self,
            id: &str,
            f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
        ) -> Result<(), ToolError> {
            if id != "s1" {
                return Err(ToolError::not_found(format!("session `{id}`"), "Open: s1."));
            }
            f(&mut One(&mut self.0.lock().unwrap()))
        }
    }

    fn registry() -> Registry {
        let components: Arc<[ComponentType]> = vec![
            ComponentType::of::<Tag>("Tag", json!({ "type": "string" })),
            ComponentType::reflect::<Health>(),
        ]
        .into();
        let mut world = World::new(WorldDesc::default());
        for component in components.iter() {
            component.register(&mut world);
        }
        let host: Arc<dyn SessionAccess> = Arc::new(Host(Mutex::new(world)));
        let mut registry = Registry::new(Grants::all());
        registry
            .register(EcsSurface::new(host, components))
            .unwrap();
        registry
    }

    #[test]
    fn ecs_schedule_reports_ambiguities() {
        let mut world = World::new(WorldDesc::default());
        let writes = |name: &'static str| crate::SystemDesc {
            name,
            reads: &[],
            writes: &["Score"],
        };
        world.add_system_with(writes("score.a"), |_| {});
        world.add_system_with(writes("score.b"), |_| {});
        world.add_system_after("missing", writes("score.c"), |_| {});
        world.allow_ambiguity("score.a", "score.c");
        world.allow_ambiguity("score.b", "score.c");
        let host: Arc<dyn SessionAccess> = Arc::new(Host(Mutex::new(world)));
        let mut registry = Registry::new(Grants::all());
        registry
            .register(EcsSurface::new(host, Vec::new().into()))
            .unwrap();
        let schedule = call(&mut registry, "ecs_schedule", json!({ "session": "s1" })).unwrap();
        assert_eq!(
            schedule["ambiguities"],
            json!([{ "first": "score.a", "second": "score.b", "on": ["Score"] }])
        );
        assert_eq!(
            schedule["unresolved"],
            json!([{ "from": "score.c", "system": "missing" }])
        );
        assert_eq!(schedule["cycles"], json!([]));
        assert_eq!(schedule["systems"][0]["sets"], json!([]));
    }

    #[test]
    fn the_entity_cap_is_a_constructor_setting() {
        let world = World::new(WorldDesc::default());
        let host: Arc<dyn SessionAccess> = Arc::new(Host(Mutex::new(world)));
        let mut registry = Registry::new(Grants::all());
        registry
            .register(EcsSurface::new(host, Vec::new().into()).max_entities(1))
            .unwrap();
        call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap();
        let full = call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap_err();
        assert!(full.to_string().contains("at most 1 entities"), "{full}");
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn tools_reach_a_world_through_session_access() {
        let mut registry = registry();
        let spawned = call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": { "Tag": "crate", "Health": { "current": 3, "regen": 0.5 } } }),
        )
        .unwrap();
        assert_eq!(spawned["entity"], "0v1");
        assert_eq!(spawned["components"]["Tag"], "crate");
        // Results key a reflected type by its path; the short name is an input alias (ECS-22).
        assert_eq!(spawned["components"][HEALTH]["current"], 3);
        let set = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": "0v1", "component": "Health", "value": { "current": 7 } }),
        )
        .unwrap();
        assert_eq!(
            set["components"][HEALTH],
            json!({ "current": 7, "regen": 0.5 })
        );
        // The path works as input too.
        let by_path = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": "0v1", "component": HEALTH, "value": { "current": 8 } }),
        )
        .unwrap();
        assert_eq!(by_path["components"][HEALTH]["current"], 8);
        call(&mut registry, "ecs_spawn", json!({ "session": "s1" })).unwrap();
        let found = call(
            &mut registry,
            "ecs_query",
            json!({ "session": "s1", "with": ["Health"] }),
        )
        .unwrap();
        assert_eq!(found["tick"], 5);
        assert_eq!(found["total"], 1);
        let gone = call(
            &mut registry,
            "ecs_despawn",
            json!({ "session": "s1", "entity": "0v1" }),
        )
        .unwrap();
        assert_eq!(gone["alive"], 1);
        // Errors name what went wrong, as the host's own did.
        let missing = call(&mut registry, "ecs_query", json!({ "session": "s9" })).unwrap_err();
        assert!(missing.to_string().contains("s1"), "{missing}");
        let dead = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": "0v1", "component": "Tag", "value": "x" }),
        )
        .unwrap_err();
        assert!(dead.to_string().contains("ecs_query"), "{dead}");
        let schedule = call(&mut registry, "ecs_schedule", json!({ "session": "s1" })).unwrap();
        assert!(schedule.is_object());
    }

    const HEALTH: &str = "euc_ecs::agent_surface::tests::Health";

    mod a {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        pub struct Health {
            pub current: i32,
        }
        impl crate::Component for Health {}
    }

    mod b {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        pub struct Health {
            pub current: i32,
        }
        impl crate::Component for Health {}
    }

    const A: &str = "euc_ecs::agent_surface::tests::a::Health";
    const B: &str = "euc_ecs::agent_surface::tests::b::Health";

    fn two_healths() -> Registry {
        let components: Arc<[ComponentType]> = vec![
            ComponentType::reflect::<a::Health>(),
            ComponentType::reflect::<b::Health>(),
            ComponentType::reflect::<Health>(),
        ]
        .into();
        let mut world = World::new(WorldDesc::default());
        for component in components.iter() {
            component.register(&mut world);
        }
        let host: Arc<dyn SessionAccess> = Arc::new(Host(Mutex::new(world)));
        let mut registry = Registry::new(Grants::all());
        registry
            .register(EcsSurface::new(host, components))
            .unwrap();
        registry
    }

    #[test]
    fn an_ambiguous_short_name_is_refused_naming_both_paths() {
        let mut registry = two_healths();
        // The schemas list the paths and no `Health` alias.
        let set = registry.tool("ecs_set").unwrap();
        let names = set.input["properties"]["component"]["enum"].clone();
        // The third `Health` is ambiguous too, so no alias is listed.
        assert_eq!(names, json!([A, B, HEALTH]));
        let spawned = call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": { A: { "current": 1 }, B: { "current": 2 } } }),
        )
        .unwrap();
        assert_eq!(spawned["components"][A]["current"], 1);
        assert_eq!(spawned["components"][B]["current"], 2);
        let refused = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": "0v1", "component": "Health", "value": { "current": 3 } }),
        )
        .unwrap_err()
        .to_string();
        assert!(refused.contains(A) && refused.contains(B), "{refused}");
        let refused = call(
            &mut registry,
            "ecs_query",
            json!({ "session": "s1", "with": ["Health"] }),
        )
        .unwrap_err()
        .to_string();
        assert!(refused.contains(A) && refused.contains(B), "{refused}");
        let found = call(
            &mut registry,
            "ecs_query",
            json!({ "session": "s1", "with": [B] }),
        )
        .unwrap();
        assert_eq!(found["total"], 1);
        // The handler refuses an ambiguous alias too, naming the paths, for a host that skips
        // schema checks.
        let types = [
            ComponentType::reflect::<a::Health>(),
            ComponentType::reflect::<b::Health>(),
        ];
        let message = find_kind(&types, "Health").err().unwrap();
        assert_eq!(
            message,
            format!("`Health` names more than one reflected type: {A}, {B}; name one by its path")
        );
    }
}
