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
use euc_reflect::{Reflect, TypeInfo, TypeKind, Value as RValue};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

/// The sandbox's default cap on live entities in a session's world, past which `ecs_spawn`
/// refuses. A host sets its own with [`EcsSurface::max_entities`].
const DEFAULT_AGENT_ENTITY_CAP: usize = 10_000;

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

    /// Registers the type with `world`, as every new session's world does.
    pub fn register(&self, world: &mut World) {
        (self.register)(world, self.name);
    }

    /// The component on `entity` as JSON, when it has one.
    pub fn get_json(&self, world: &World, entity: Entity) -> Option<Value> {
        (self.get)(world, entity)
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
        let names: Vec<&str> = self.components.iter().map(|c| c.name).collect();
        let mut by_name = serde_json::Map::new();
        for component in self.components.iter() {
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
                "Returns the session's tick systems with what each reads and writes, the conflict-free waves they run in, and the pairs that conflict.",
                Permission::WorldRead,
            )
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
        let set = call(
            &mut registry,
            "ecs_set",
            json!({ "session": "s1", "entity": "0v1", "component": "Health", "value": { "current": 7 } }),
        )
        .unwrap();
        assert_eq!(
            set["components"]["Health"],
            json!({ "current": 7, "regen": 0.5 })
        );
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
}
