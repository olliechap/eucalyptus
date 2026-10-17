//! Level edits as shell commands.
//!
//! Every change to a level is one [`WorldEdit`] (`world.edit`): actors to remove, prefab files
//! to write, actors to add and component values to set, in one transaction, so it is one undo
//! step. The planners below work out an edit from the open [`WorldDocument`] (duplicate, paste,
//! delete with children, reparent, prefab create, place, apply and break, transforms in world
//! space); the studio and the agent tools run what they plan.

use std::collections::{BTreeMap, BTreeSet};

use mer_editor_core::{
    CommandCtx, CommandError, CommandInfo, CommandSpec, Disabled, EditorCommand, SelectionItem,
    TxTarget, Undo,
};
use mer_reflect::Value;
use serde_json::{json, Value as Json};

use crate::actor::{fresh_guid, guid_text, member_guid, parse_guid, Actor, MemberOf, PrefabLink};
use crate::component::{structv, ComponentRegistry, Transform, TRANSFORM};
use crate::document::{WorldDocument, ACTOR_META, MEMBER_LINK, PREFAB_LINK};
use crate::error::WorldEditorError;
use crate::math::{Vec3d, Xform};
use crate::prefab::{applied, expand, Prefab};

/// One undoable change to a level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldEdit {
    pub label: String,
    /// Removed first.
    pub despawn: Vec<u64>,
    /// Prefab files created, by project path.
    pub create_assets: Vec<(String, Value)>,
    /// Prefab files rewritten.
    pub write_assets: Vec<(String, Value)>,
    /// Added after the removals; prefab instance roots bring their parts when the parts are not
    /// listed.
    pub spawn: Vec<Actor>,
    /// Component values set last; [`Value::Unit`] removes a component.
    pub set: Vec<(u64, String, Value)>,
    /// The selection afterwards, when it changes.
    pub select: Option<Vec<u64>>,
    /// Edits with the same key close together are one undo step (nudges, sliders).
    pub merge: Option<u64>,
}

impl WorldEdit {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.despawn.is_empty()
            && self.create_assets.is_empty()
            && self.write_assets.is_empty()
            && self.spawn.is_empty()
            && self.set.is_empty()
    }

    /// GUIDs this edit adds, roots first.
    pub fn spawned(&self) -> Vec<u64> {
        self.spawn.iter().map(|a| a.guid).collect()
    }
}

fn entity(guid: u64, component: &str) -> TxTarget {
    TxTarget::Entity {
        entity: guid,
        component: component.to_string(),
    }
}

impl EditorCommand for WorldEdit {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn can_execute(&self, _ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        if self.is_empty() && self.select.is_none() {
            return Err(Disabled::new("There is nothing to change."));
        }
        Ok(())
    }

    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        ctx.set_label(self.label.clone());
        if !self.despawn.is_empty() {
            ctx.despawn(self.despawn.clone())?;
        }
        for (path, content) in &self.create_assets {
            ctx.create_asset(path, content.clone())?;
        }
        for (path, content) in &self.write_assets {
            ctx.set(&TxTarget::asset(path.clone()), content.clone())?;
        }
        if !self.spawn.is_empty() {
            let mut actors = self.spawn.clone();
            let listed: BTreeSet<u64> = actors.iter().map(|a| a.guid).collect();
            let registry = ComponentRegistry::with_builtins();
            for actor in &self.spawn {
                let Some(link) = &actor.prefab else {
                    continue;
                };
                let value = ctx.read(&TxTarget::asset(link.path.clone()))?;
                if value == Value::Unit {
                    return Err(CommandError::new(format!(
                        "there is no prefab {}",
                        link.path
                    )));
                }
                let prefab =
                    Prefab::from_value(&value).map_err(|e| CommandError::new(e.to_string()))?;
                let (parts, _) = expand(&prefab, actor.guid, &link.overrides, &registry);
                actors.extend(parts.into_iter().filter(|p| !listed.contains(&p.guid)));
            }
            for actor in &mut actors {
                if let Some(link) = &mut actor.prefab {
                    link.overrides.clear();
                }
            }
            let guids: Vec<u64> = actors.iter().map(|a| a.guid).collect();
            let values = actors.iter().map(|a| a.to_value(true)).collect();
            ctx.spawn(guids, Value::List(values))?;
        }
        for (guid, component, value) in &self.set {
            ctx.set(&entity(*guid, component), value.clone())?;
        }
        if let Some(select) = &self.select {
            let items: Vec<SelectionItem> = select
                .iter()
                .map(|g| SelectionItem::Entity { entity: *g })
                .collect();
            if items.is_empty() {
                ctx.select_clear();
            } else {
                let primary = items.first().cloned();
                ctx.select(items, primary);
            }
        }
        ctx.set_result(json!({
            "entities": self.spawn.iter().map(|a| guid_text(a.guid)).collect::<Vec<_>>(),
            "removed": self.despawn.len(),
            "changed": self.set.len(),
        }));
        Ok(if self.is_empty() {
            Undo::NotUndoable
        } else {
            Undo::Tracked
        })
    }

    fn merge_key(&self) -> Option<u64> {
        self.merge
    }
}

impl CommandSpec for WorldEdit {
    const ID: &'static str = "world.edit";

    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Edit the level",
            "Removes, adds and changes actors in one undo step. Actors are {guid, name, parent, folder, prefab, components: {Type: value}}; GUIDs are 16 hex digits.",
        )
        .args(json!({
            "type": "object",
            "properties": {
                "label": {"type": "string"},
                "despawn": {"type": "array", "items": {"type": "string"}},
                "spawn": {"type": "array", "items": {"type": "object"}},
                "set": {"type": "array", "items": {"type": "object", "properties": {
                    "guid": {"type": "string"},
                    "component": {"type": "string"},
                    "value": {}
                }, "required": ["guid", "component"]}},
                "select": {"type": "array", "items": {"type": "string"}},
                "merge": {"type": "string", "description": "Edits with the same text close together are one undo step."}
            },
            "additionalProperties": false
        }))
    }

    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let registry = ComponentRegistry::with_builtins();
        let guid = |json: &Json| -> Result<u64, CommandError> {
            json.as_str()
                .and_then(parse_guid)
                .ok_or_else(|| CommandError::new(format!("{json} is not a GUID (16 hex digits)")))
        };
        let list = |name: &str| {
            args.get(name)
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let mut edit = WorldEdit::new(
            args.get("label")
                .and_then(Json::as_str)
                .unwrap_or("Edit the level"),
        );
        for item in list("despawn") {
            edit.despawn.push(guid(&item)?);
        }
        for item in list("spawn") {
            edit.spawn.push(
                actor_from_json(&item, &registry).map_err(|e| CommandError::new(e.to_string()))?,
            );
        }
        for item in list("set") {
            let target = guid(item.get("guid").unwrap_or(&Json::Null))?;
            let component = item
                .get("component")
                .and_then(Json::as_str)
                .ok_or_else(|| CommandError::new("set needs a component"))?
                .to_string();
            let like = registry.get(&component).map(|t| t.default.clone());
            let value = mer_editor_core::inspect::value_from_json(
                item.get("value").unwrap_or(&Json::Null),
                like.as_ref(),
            )
            .map_err(CommandError::new)?;
            edit.set.push((target, component, value));
        }
        if let Some(select) = args.get("select").and_then(Json::as_array) {
            edit.select = Some(select.iter().map(guid).collect::<Result<_, _>>()?);
        }
        edit.merge = args.get("merge").and_then(Json::as_str).map(merge_key);
        Ok(edit)
    }
}

/// A merge key from text.
pub fn merge_key(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// An actor as JSON, for agents: GUIDs as hex text and components by type name.
pub fn actor_to_json(actor: &Actor) -> Json {
    json!({
        "guid": guid_text(actor.guid),
        "name": actor.name,
        "parent": actor.parent.map(guid_text),
        "folder": actor.folder,
        "prefab": actor.prefab.as_ref().map(|p| p.path.clone()),
        "components": actor
            .components
            .iter()
            .map(|(k, v)| (k.clone(), mer_reflect::patch::to_json(v)))
            .collect::<serde_json::Map<_, _>>(),
    })
}

/// An actor from JSON: a missing GUID gets a fresh one, and components take the shape of the
/// registry's default for their type.
pub fn actor_from_json(
    json: &Json,
    registry: &ComponentRegistry,
) -> Result<Actor, WorldEditorError> {
    let text = |name: &str| json.get(name).and_then(Json::as_str);
    let guid = match text("guid") {
        Some(t) => {
            parse_guid(t).ok_or_else(|| WorldEditorError::Invalid(format!("{t} is not a GUID")))?
        }
        None => fresh_guid(),
    };
    let mut actor = Actor::new(guid, text("name").unwrap_or("Actor"));
    actor.folder = text("folder").unwrap_or("").to_string();
    actor.parent = match text("parent") {
        Some(t) if !t.is_empty() => Some(
            parse_guid(t).ok_or_else(|| WorldEditorError::Invalid(format!("{t} is not a GUID")))?,
        ),
        _ => None,
    };
    if let Some(path) = text("prefab").filter(|p| !p.is_empty()) {
        actor.prefab = Some(PrefabLink {
            path: path.to_string(),
            overrides: Vec::new(),
        });
    }
    if let Some(Json::Object(components)) = json.get("components") {
        for (name, value) in components {
            if !crate::ron_value::is_name(name) {
                return Err(WorldEditorError::Invalid(format!(
                    "{name} is not a component name"
                )));
            }
            let like = registry.get(name).map(|t| t.default.clone());
            let value = mer_editor_core::inspect::value_from_json(value, like.as_ref())
                .map_err(|e| WorldEditorError::Invalid(format!("{name}: {e}")))?;
            actor.components.insert(name.clone(), value);
        }
    }
    Ok(actor)
}

/// The top-level actors among `guids`: those without an ancestor also in the set. A prefab part
/// stands for its instance root.
pub fn roots_of(doc: &WorldDocument, guids: &[u64]) -> Vec<u64> {
    let mut set: Vec<u64> = Vec::new();
    for guid in guids {
        let Some(actor) = doc.actor(*guid) else {
            continue;
        };
        let g = actor.member.map_or(*guid, |m| m.root);
        if !set.contains(&g) {
            set.push(g);
        }
    }
    let all: BTreeSet<u64> = set.iter().copied().collect();
    set.into_iter()
        .filter(|g| !all.iter().any(|a| *a != *g && doc.is_ancestor(*a, *g)))
        .collect()
}

/// Deletes actors with their children; a prefab part deletes its whole instance.
pub fn delete(doc: &WorldDocument, guids: &[u64]) -> WorldEdit {
    let roots = roots_of(doc, guids);
    let mut gone: Vec<u64> = Vec::new();
    for root in &roots {
        if !gone.contains(root) {
            gone.push(*root);
        }
        for child in doc.descendants(*root) {
            if !gone.contains(&child) {
                gone.push(child);
            }
        }
    }
    let mut edit = WorldEdit::new(match roots.len() {
        1 => format!("Delete {}", name_of(doc, roots[0])),
        n => format!("Delete {n} actors"),
    });
    edit.despawn = gone;
    edit.select = Some(Vec::new());
    edit
}

fn name_of(doc: &WorldDocument, guid: u64) -> String {
    doc.actor(guid)
        .map(|a| {
            if a.name.is_empty() {
                guid_text(guid)
            } else {
                a.name.clone()
            }
        })
        .unwrap_or_else(|| guid_text(guid))
}

/// Copies of actors and their children with fresh GUIDs, moved by `offset` metres; instance
/// roots copy as instances.
pub fn duplicate(doc: &WorldDocument, guids: &[u64], offset: Vec3d) -> WorldEdit {
    let roots = roots_of(doc, guids);
    let mut map: BTreeMap<u64, u64> = BTreeMap::new();
    let mut out: Vec<Actor> = Vec::new();
    for root in &roots {
        let mut chain = vec![*root];
        chain.extend(
            doc.descendants(*root)
                .into_iter()
                .filter(|g| doc.actor(*g).is_some_and(|a| a.member.is_none())),
        );
        for guid in chain {
            map.insert(guid, fresh_guid());
        }
    }
    for (old, new) in &map {
        let Some(actor) = doc.actor(*old) else {
            continue;
        };
        let mut copy = actor.clone();
        copy.guid = *new;
        copy.parent = actor.parent.map(|p| map.get(&p).copied().unwrap_or(p));
        if roots.contains(old) {
            let world = doc.world_xform(*old);
            let moved = Xform {
                position: world.position + offset,
                ..world
            };
            let local = doc.parent_xform(*old).relative(&moved);
            copy.components.insert(
                TRANSFORM.into(),
                Transform::from_xform(&local, Some(&actor.transform())).to_value(),
            );
        }
        if let Some(link) = &mut copy.prefab {
            // The copy keeps the instance's edits: work them out against the prefab.
            if let Ok(prefab) = doc.peek_prefab(&link.path) {
                link.overrides = crate::prefab::overrides_of(&prefab, doc.parts_of(*old));
            }
        }
        out.push(copy);
    }
    // Parts of copied instances, with their edits kept, come from the overrides at spawn.
    out.sort_by_key(|a| {
        roots
            .iter()
            .position(|r| map.get(r) == Some(&a.guid))
            .unwrap_or(usize::MAX)
    });
    let mut edit = WorldEdit::new(match roots.len() {
        1 => format!("Duplicate {}", name_of(doc, roots[0])),
        n => format!("Duplicate {n} actors"),
    });
    edit.select = Some(roots.iter().filter_map(|r| map.get(r).copied()).collect());
    edit.spawn = out;
    edit
}

/// Sets world transforms, written relative to each actor's parent.
pub fn set_world_transforms(doc: &WorldDocument, label: &str, items: &[(u64, Xform)]) -> WorldEdit {
    let mut edit = WorldEdit::new(label);
    for (guid, world) in items {
        if doc.actor(*guid).is_none() {
            continue;
        }
        let local = doc.local_for(*guid, world);
        edit.set.push((*guid, TRANSFORM.into(), local.to_value()));
    }
    edit
}

/// Name, parent and folder. Changing the parent keeps where the actor is in the world.
pub fn set_meta(
    doc: &WorldDocument,
    guid: u64,
    name: Option<&str>,
    parent: Option<Option<u64>>,
    folder: Option<&str>,
) -> Result<WorldEdit, WorldEditorError> {
    let actor = doc
        .actor(guid)
        .ok_or_else(|| WorldEditorError::NotFound(format!("actor {}", guid_text(guid))))?;
    let new_parent = parent.unwrap_or(actor.parent);
    if let Some(p) = new_parent {
        if p == guid || doc.is_ancestor(guid, p) || doc.actor(p).is_none() {
            return Err(WorldEditorError::Invalid(
                "an actor cannot go under itself or one of its children".into(),
            ));
        }
    }
    if new_parent != actor.parent && actor.member.is_some() {
        return Err(WorldEditorError::Invalid(
            "parts of a prefab instance keep their place; break the instance first".into(),
        ));
    }
    let name = name.unwrap_or(&actor.name);
    let folder = folder.unwrap_or(&actor.folder);
    let meta = structv(
        "Actor",
        vec![
            ("name", Value::Str(name.to_string())),
            (
                "parent",
                Value::Str(new_parent.map(guid_text).unwrap_or_default()),
            ),
            ("folder", Value::Str(folder.to_string())),
        ],
    );
    let label = if new_parent != actor.parent {
        format!(
            "Move {} under {}",
            actor.name,
            new_parent.map_or("the level".into(), |p| name_of(doc, p))
        )
    } else if name != actor.name {
        format!("Rename {} to {name}", actor.name)
    } else {
        format!("Move {} to folder {folder}", actor.name)
    };
    let mut edit = WorldEdit::new(label);
    edit.set.push((guid, ACTOR_META.into(), meta));
    if new_parent != actor.parent {
        let world = doc.world_xform(guid);
        let parent_world = new_parent.map_or(Xform::IDENTITY, |p| doc.world_xform(p));
        let local = parent_world.relative(&world);
        edit.set.push((
            guid,
            TRANSFORM.into(),
            Transform::from_xform(&local, Some(&actor.transform())).to_value(),
        ));
    }
    Ok(edit)
}

/// Turns the selection into a prefab file at `path` and puts an instance where it was.
pub fn prefab_create(
    doc: &WorldDocument,
    guids: &[u64],
    path: &str,
    name: &str,
) -> Result<WorldEdit, WorldEditorError> {
    let roots = roots_of(doc, guids);
    if roots.is_empty() {
        return Err(WorldEditorError::Invalid(
            "select actors to make a prefab from".into(),
        ));
    }
    let mut members: Vec<u64> = Vec::new();
    for root in &roots {
        if doc.actor(*root).is_some_and(|a| a.prefab.is_some()) {
            return Err(WorldEditorError::Invalid(
                "a prefab inside a prefab arrives later; break that instance first".into(),
            ));
        }
        members.push(*root);
        members.extend(doc.descendants(*root));
    }
    // The instance sits at the first root's position, on the ground of its parent.
    let first = doc.world_xform(roots[0]);
    let origin = Xform::at(first.position);
    let parent = doc.actor(roots[0]).and_then(|a| a.parent);
    let parts: Vec<(Actor, Xform)> = members
        .iter()
        .filter_map(|g| Some((doc.actor(*g)?.clone(), doc.world_xform(*g))))
        .map(|(mut a, w)| {
            if roots.contains(&a.guid) {
                a.parent = None;
            }
            (a, w)
        })
        .collect();
    let prefab = Prefab::from_actors(name, &parts, &origin);
    let root_guid = fresh_guid();
    let mut root = Actor::new(root_guid, name).with_prefab(path);
    root.parent = parent;
    root.folder = doc
        .actor(roots[0])
        .map_or_else(String::new, |a| a.folder.clone());
    let local = parent
        .map_or(Xform::IDENTITY, |p| doc.world_xform(p))
        .relative(&origin);
    root.components.insert(
        TRANSFORM.into(),
        Transform::from_xform(&local, None).to_value(),
    );
    let mut edit = WorldEdit::new(format!("Make prefab {name}"));
    edit.despawn = members;
    edit.create_assets
        .push((path.to_string(), prefab.to_value()));
    edit.spawn.push(root);
    edit.select = Some(vec![root_guid]);
    Ok(edit)
}

/// An instance of the prefab at `path` placed at `at` (world), under `parent`.
pub fn prefab_place(
    doc: &WorldDocument,
    path: &str,
    at: &Xform,
    parent: Option<u64>,
) -> Result<WorldEdit, WorldEditorError> {
    let prefab = doc.peek_prefab(path)?;
    let guid = fresh_guid();
    let mut root = Actor::new(
        guid,
        if prefab.name.is_empty() {
            "Prefab"
        } else {
            &prefab.name
        },
    )
    .with_prefab(path);
    root.parent = parent;
    let local = parent
        .map_or(Xform::IDENTITY, |p| doc.world_xform(p))
        .relative(at);
    root.components.insert(
        TRANSFORM.into(),
        Transform::from_xform(&local, None).to_value(),
    );
    let mut edit = WorldEdit::new(format!("Place {}", root.name));
    edit.spawn.push(root);
    edit.select = Some(vec![guid]);
    Ok(edit)
}

/// Writes instance `root`'s changes into its prefab file. Other instances pick them up.
pub fn prefab_apply(doc: &WorldDocument, root: u64) -> Result<WorldEdit, WorldEditorError> {
    let actor = doc
        .actor(root)
        .ok_or_else(|| WorldEditorError::NotFound(format!("actor {}", guid_text(root))))?;
    let link = actor.prefab.as_ref().ok_or_else(|| {
        WorldEditorError::Invalid(format!("{} is not a prefab instance", actor.name))
    })?;
    let prefab = doc.peek_prefab(&link.path)?;
    let parts = doc.parts_of(root);
    let next = applied(&prefab, &parts);
    let mut edit = WorldEdit::new(format!("Apply {} to {}", actor.name, link.path));
    edit.write_assets.push((link.path.clone(), next.to_value()));
    // Other instances of the same prefab take the new values where they had no edit of their own.
    for other in doc.actors().filter(|a| a.guid != root) {
        let Some(other_link) = &other.prefab else {
            continue;
        };
        if other_link.path != link.path {
            continue;
        }
        let other_parts = doc.parts_of(other.guid);
        let own = crate::prefab::overrides_of(&prefab, other_parts.iter().copied());
        let (fresh, _) = expand(&next, other.guid, &own, &doc.registry);
        for part in fresh {
            if let Some(live) = doc.actor(part.guid) {
                for (component, value) in &part.components {
                    if live.components.get(component) != Some(value) {
                        edit.set.push((part.guid, component.clone(), value.clone()));
                    }
                }
            }
        }
    }
    Ok(edit)
}

/// Makes instance `root`'s parts plain actors; the root stays as their parent.
pub fn prefab_break(doc: &WorldDocument, root: u64) -> Result<WorldEdit, WorldEditorError> {
    let actor = doc
        .actor(root)
        .ok_or_else(|| WorldEditorError::NotFound(format!("actor {}", guid_text(root))))?;
    if actor.prefab.is_none() {
        return Err(WorldEditorError::Invalid(format!(
            "{} is not a prefab instance",
            actor.name
        )));
    }
    let mut edit = WorldEdit::new(format!("Break {}", actor.name));
    edit.set.push((root, PREFAB_LINK.into(), Value::Unit));
    for part in doc.parts_of(root) {
        edit.set.push((part.guid, MEMBER_LINK.into(), Value::Unit));
    }
    Ok(edit)
}

/// Actors copied as text for the clipboard: top-level ones carry their world transform.
pub fn copy_text(doc: &WorldDocument, guids: &[u64]) -> String {
    let roots = roots_of(doc, guids);
    let mut items = Vec::new();
    for root in &roots {
        let mut chain = vec![*root];
        chain.extend(
            doc.descendants(*root)
                .into_iter()
                .filter(|g| doc.actor(*g).is_some_and(|a| a.member.is_none())),
        );
        for guid in chain {
            let Some(actor) = doc.actor(guid) else {
                continue;
            };
            let mut copy = actor.clone();
            if guid == *root {
                copy.parent = None;
                let world = doc.world_xform(guid);
                copy.components.insert(
                    TRANSFORM.into(),
                    Transform::from_xform(&world, Some(&actor.transform())).to_value(),
                );
            }
            if let Some(link) = &mut copy.prefab {
                if let Ok(prefab) = doc.peek_prefab(&link.path) {
                    link.overrides = crate::prefab::overrides_of(&prefab, doc.parts_of(guid));
                }
            }
            items.push(copy.to_value(false));
        }
    }
    let mut text = crate::ron_value::write(&structv(
        "WorldClipboard",
        vec![("actors", Value::List(items))],
    ));
    text.push('\n');
    text
}

/// Pastes clipboard text as new actors, moved so the first lands at `at` when given.
pub fn paste(text: &str, at: Option<Vec3d>) -> Result<WorldEdit, WorldEditorError> {
    let value =
        crate::ron_value::read(text).map_err(|e| WorldEditorError::Invalid(e.to_string()))?;
    let Some(Value::List(items)) = value.field("actors") else {
        return Err(WorldEditorError::Invalid(
            "the clipboard holds no actors".into(),
        ));
    };
    let actors: Vec<Actor> = items
        .iter()
        .map(Actor::from_value)
        .collect::<Result<_, _>>()?;
    let mut map: BTreeMap<u64, u64> = BTreeMap::new();
    for actor in &actors {
        map.insert(actor.guid, fresh_guid());
    }
    let first_top = actors
        .iter()
        .find(|a| a.parent.is_none())
        .map(|a| a.transform());
    let shift = match (at, first_top) {
        (Some(at), Some(t)) => at - Vec3d::from_array(t.position),
        _ => Vec3d::ZERO,
    };
    let mut out = Vec::new();
    let mut roots = Vec::new();
    for actor in actors {
        let mut copy = actor.clone();
        copy.guid = map[&actor.guid];
        copy.member = None;
        copy.parent = actor.parent.and_then(|p| map.get(&p).copied());
        if copy.parent.is_none() {
            let mut t = actor.transform();
            t.position = (Vec3d::from_array(t.position) + shift).to_array();
            copy.components.insert(TRANSFORM.into(), t.to_value());
            roots.push(copy.guid);
        }
        out.push(copy);
    }
    let mut edit = WorldEdit::new(match roots.len() {
        1 => format!("Paste {}", out[0].name),
        n => format!("Paste {n} actors"),
    });
    edit.select = Some(roots);
    edit.spawn = out;
    Ok(edit)
}

/// Marks part `member` of instance `root`, for building actors in code.
pub fn part_guid(root: u64, member: u64) -> (u64, MemberOf) {
    (member_guid(root, member), MemberOf { root, member })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{MeshShape, StaticMesh, STATIC_MESH};
    use mer_editor_core::{Author, EditorCore};

    fn level() -> WorldDocument {
        let mut doc = WorldDocument::new("/nowhere");
        doc.insert(Actor::new(1, "Table").with_transform(Transform::at([1.0, 0.0, 0.0])));
        let mut cup = Actor::new(2, "Cup")
            .with_transform(Transform::at([0.0, 1.0, 0.0]))
            .with(
                STATIC_MESH,
                StaticMesh::primitive(MeshShape::Box, [0.1; 3]).to_value(),
            );
        cup.parent = Some(1);
        doc.insert(cup);
        doc
    }

    fn run(core: &mut EditorCore, doc: &mut WorldDocument, edit: &WorldEdit) {
        core.invoke(
            edit,
            &Author::local("test"),
            &mer_agent_surface::Grants::all(),
            doc,
            mer_editor_core::DocumentId::new("level:test"),
            false,
        )
        .unwrap();
    }

    fn undo(core: &mut EditorCore, doc: &mut WorldDocument) {
        core.invoke_by_id(
            "edit.undo",
            &json!({}),
            &Author::local("test"),
            &mer_agent_surface::Grants::all(),
            doc,
            mer_editor_core::DocumentId::new("level:test"),
            false,
        )
        .unwrap();
    }

    #[test]
    fn duplicate_delete_and_reparent_are_one_undo_step_each() {
        let mut core = EditorCore::new();
        let mut doc = level();
        let before = doc.snapshot().hash;
        let dup = duplicate(&doc, &[2, 1], Vec3d::new(0.0, 0.0, 2.0));
        assert_eq!(dup.spawn.len(), 2, "the table and its cup, once");
        run(&mut core, &mut doc, &dup);
        assert_eq!(doc.len(), 4);
        let copy = dup.select.clone().unwrap()[0];
        assert_eq!(doc.world_xform(copy).position, Vec3d::new(1.0, 0.0, 2.0));
        undo(&mut core, &mut doc);
        assert_eq!(doc.snapshot().hash, before);

        let gone = delete(&doc, &[1]);
        run(&mut core, &mut doc, &gone);
        assert!(doc.is_empty());
        undo(&mut core, &mut doc);
        assert_eq!(doc.snapshot().hash, before);

        let lift = set_meta(&doc, 2, None, Some(None), None).unwrap();
        run(&mut core, &mut doc, &lift);
        assert_eq!(doc.actor(2).unwrap().parent, None);
        assert_eq!(doc.world_xform(2).position, Vec3d::new(1.0, 1.0, 0.0));
        assert!(set_meta(&doc, 1, None, Some(Some(1)), None).is_err());
        undo(&mut core, &mut doc);
        assert_eq!(doc.snapshot().hash, before);
    }

    #[test]
    fn copy_and_paste_make_fresh_actors_at_a_point() {
        let doc = level();
        let text = copy_text(&doc, &[1]);
        let edit = paste(&text, Some(Vec3d::new(5.0, 0.0, 5.0))).unwrap();
        assert_eq!(edit.spawn.len(), 2);
        assert!(edit.spawn.iter().all(|a| doc.actor(a.guid).is_none()));
        assert_eq!(edit.spawn[0].transform().position, [5.0, 0.0, 5.0]);
        assert_eq!(edit.spawn[1].parent, Some(edit.spawn[0].guid));
    }

    #[test]
    fn json_round_trips_actors() {
        let registry = ComponentRegistry::with_builtins();
        let actor = level().actor(2).unwrap().clone();
        let back = actor_from_json(&actor_to_json(&actor), &registry).unwrap();
        assert_eq!(back, actor);
        let args = json!({"spawn": [actor_to_json(&actor)], "label": "x"});
        let edit = WorldEdit::from_args(&args).unwrap();
        assert_eq!(edit.spawn[0], actor);
    }

    /// Make a prefab, place a second instance, override a part, apply it to the prefab (the
    /// other instance follows) and break an instance: each is one undo step.
    #[test]
    fn prefabs_make_place_apply_and_break_as_one_undo_step_each() {
        let mut core = EditorCore::new();
        let mut doc = level();
        let before = doc.snapshot().hash;
        let path = "world/test/prefabs/table.prefab.ron";
        let make = prefab_create(&doc, &[1, 2], path, "Table set").unwrap();
        assert_eq!(
            make.despawn,
            [1, 2],
            "the root of the selection and its children"
        );
        run(&mut core, &mut doc, &make);
        let root = make.select.clone().unwrap()[0];
        assert_eq!(
            doc.parts_of(root).len(),
            2,
            "the table and its cup are parts"
        );
        assert!(doc.actor(1).is_none());
        assert_eq!(doc.world_xform(root).position, Vec3d::new(1.0, 0.0, 0.0));
        undo(&mut core, &mut doc);
        assert_eq!(doc.snapshot().hash, before);
        assert!(
            doc.peek_prefab(path).is_err(),
            "undo takes the new file back"
        );
        run(&mut core, &mut doc, &make);

        let place = prefab_place(&doc, path, &Xform::at(Vec3d::new(5.0, 0.0, 0.0)), None).unwrap();
        run(&mut core, &mut doc, &place);
        let other = place.spawn[0].guid;
        let cup_of = |doc: &WorldDocument, root: u64| {
            doc.parts_of(root)
                .into_iter()
                .find(|a| a.name == "Cup")
                .map(|a| a.guid)
                .unwrap()
        };
        assert_eq!(
            doc.world_xform(cup_of(&doc, other)).position,
            Vec3d::new(5.0, 1.0, 0.0)
        );
        let cup = cup_of(&doc, root);
        let moved = set_world_transforms(
            &doc,
            "Move cup",
            &[(cup, Xform::at(Vec3d::new(1.0, 2.0, 0.0)))],
        );
        run(&mut core, &mut doc, &moved);
        let prefab = doc.peek_prefab(path).unwrap();
        assert_eq!(
            crate::prefab::overrides_of(&prefab, doc.parts_of(root)).len(),
            1
        );

        let mid = doc.snapshot().hash;
        let apply = prefab_apply(&doc, root).unwrap();
        run(&mut core, &mut doc, &apply);
        let prefab = doc.peek_prefab(path).unwrap();
        assert!(crate::prefab::overrides_of(&prefab, doc.parts_of(root)).is_empty());
        assert_eq!(
            doc.world_xform(cup_of(&doc, other)).position,
            Vec3d::new(5.0, 2.0, 0.0),
            "the other instance follows the prefab"
        );
        undo(&mut core, &mut doc);
        assert_eq!(doc.snapshot().hash, mid);
        assert_eq!(
            doc.world_xform(cup_of(&doc, other)).position,
            Vec3d::new(5.0, 1.0, 0.0)
        );

        let split = prefab_break(&doc, other).unwrap();
        run(&mut core, &mut doc, &split);
        assert!(doc.actor(other).unwrap().prefab.is_none());
        assert!(
            doc.parts_of(other).is_empty(),
            "its parts are plain actors now"
        );
        assert!(prefab_break(&doc, other).is_err());
        undo(&mut core, &mut doc);
        assert_eq!(doc.snapshot().hash, mid);
    }
}
